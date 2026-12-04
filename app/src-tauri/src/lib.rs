pub mod attachments;
pub mod config;
pub mod db;
pub mod import;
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
use crate::scheduler::SchedulerStatus;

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
        let _ = self.app.emit("task-output", json!({ "taskId": task_id }));
    }

    fn clipboard(&self, text: &str) {
        use tauri_plugin_clipboard_manager::ClipboardExt;
        let _ = self.app.clipboard().write_text(text);
    }

    fn clipboard_task(&self, text: &str, files: &[PathBuf]) -> Result<(), String> {
        if files.is_empty() {
            self.clipboard(text);
            return Ok(());
        }
        // Windows 下同一次写入 CF_HDROP（文件本体）与 CF_UNICODETEXT（Prompt + 路径）；
        // 其它系统不支持文件对象，退化为写入合并后的文本，保证 Prompt 不被覆盖。
        match attachments::copy_files_to_clipboard(files, Some(text)) {
            Ok(()) => Ok(()),
            Err(err) => {
                use tauri_plugin_clipboard_manager::ClipboardExt;
                self.app
                    .clipboard()
                    .write_text(text)
                    .map_err(|e| format!("{err}；写入文本也失败: {e}"))
            }
        }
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
    scheduler_status: Arc<Mutex<SchedulerStatus>>,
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
    unknown_logs_month: i64,
    warn_threshold: f64,
    usage_aggregate: String,
    last_log_at: Option<String>,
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
    /// 实际唤起方式：app（应用包）/ cli（命令行）/ path（文件路径）
    launcher: Option<String>,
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
    tags: Option<Vec<String>>,
    work_dir: Option<String>,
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
    let path = dir.join("app.log");
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > 5 * 1024 * 1024 {
            let _ = fs::rename(&path, dir.join("app.log.1"));
        }
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = file.write_all(line.as_bytes());
    }
}

fn setup_tray(app: &AppHandle) -> Result<(), String> {
    let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)
        .map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let quit = MenuItem::with_id(app, "quit", "退出 WorkSinan", true, None::<&str>)
        .map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let menu =
        Menu::with_items(app, &[&show, &quit]).map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png"))
        .map_err(|e| format!("加载托盘图标失败: {e}"))?;

    TrayIconBuilder::with_id("worksinan-tray")
        .icon(icon)
        .tooltip("WorkSinan")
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
    let conn = match db::init(&db_path) {
        Ok(conn) => conn,
        Err(e) => {
            append_app_log(&root, &format!("[startup] 数据库初始化失败: {e}"));
            // 启动阶段失败时用原生对话框提示，避免用户只看到闪退
            use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
            app.dialog()
                .message(format!(
                    "数据库初始化失败，工作区数据未被修改。\n\n{e}\n\n数据库位置：\n{}\n\n如需恢复，可使用同目录下的 .bak-时间戳 备份文件。",
                    db_path.display()
                ))
                .title("WorkSinan 启动失败")
                .kind(MessageDialogKind::Error)
                .blocking_show();
            return Err(e);
        }
    };
    workspace::sync_documents(&conn, &root)?;
    if let Ok(count) = db::reset_interrupted_tasks(&conn) {
        if count > 0 {
            append_app_log(
                &root,
                &format!("[startup] 已复位 {count} 个上次异常退出遗留的执行中任务"),
            );
        }
    }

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
        scheduler_status: Arc::new(Mutex::new(SchedulerStatus::default())),
    };
    app.manage(state);

    let state = app.state::<AppState>();
    // 接管仍在桌面 AI / MCP 客户端里执行的任务：保持 running 并恢复产物监听，
    // 不能按“上次异常退出”直接标失败。
    let adopted = {
        let sink: Arc<dyn EventSink> = Arc::new(AppSink { app: app.clone() });
        runner::adopt_external_runs(&root, &state.db, &state.running, &sink)
    };
    if adopted > 0 {
        append_app_log(
            &root,
            &format!("[startup] 已接管 {adopted} 个仍在外部执行的任务"),
        );
    }
    setup_tray(app)?;
    launch_mcp(app, &state);
    scheduler::start_scheduler(
        app.clone(),
        state.db.clone(),
        state.config.clone(),
        state.running.clone(),
        state.scheduler_status.clone(),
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
    append_app_log(&root, "WorkSinan 启动完成");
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
    let raw = PathBuf::from(path.trim());
    if raw.as_os_str().is_empty() {
        return Err("产物目录为空".to_string());
    }
    // 品牌升级前的产物目录自动映射到新工作区
    let target = if raw.exists() {
        raw
    } else {
        legacy_output_fallback(&raw)
    };
    if !target.exists() {
        return Err(format!("产物目录不存在: {}", target.display()));
    }
    app.opener()
        .open_path(target.to_string_lossy().to_string(), None::<String>)
        .map_err(|e| format!("打开产物目录失败: {e}"))
}

fn legacy_output_fallback(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    for (from, to) in [
        ("\\WorkAssistant\\", "\\WorkSinan\\"),
        ("/WorkAssistant/", "/WorkSinan/"),
    ] {
        if text.contains(from) {
            let candidate = PathBuf::from(text.replace(from, to));
            if candidate.exists() {
                return candidate;
            }
        }
    }
    path.to_path_buf()
}

/// 品牌升级后数据库里的旧产物路径可能已失效，读取前做一次映射
fn resolve_task_output(mut task: Task) -> Task {
    if let Some(dir) = task.output_dir.clone() {
        let path = PathBuf::from(&dir);
        if !path.exists() {
            let fallback = legacy_output_fallback(&path);
            if fallback.exists() {
                task.output_dir = Some(fallback.to_string_lossy().to_string());
            }
        }
    }
    task
}

#[tauri::command]
fn open_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<(), String> {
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
fn read_document_content(state: State<'_, AppState>, rel_path: String) -> Result<String, String> {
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
    let rel_path = workspace::create_document(&root, &doc_type, &title, &tags.unwrap_or_default())?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc =
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引创建失败".to_string())?;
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
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        // 覆盖前把旧内容存成历史版本，列表页才能回滚到上一版
        if let Some(doc) = db::get_document_by_rel(&conn, &rel_path)? {
            if let Ok(previous) = workspace::read_document(&root, &rel_path) {
                if previous != content {
                    let _ = db::record_document_version(&conn, &doc.id, &rel_path, &previous);
                }
            }
        }
    }
    workspace::save_document(&root, &rel_path, &content)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc =
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引更新失败".to_string())?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(doc)
}

#[tauri::command]
fn rename_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    title: String,
) -> Result<Document, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    // 重命名会走「新建文件 + 重新索引」，文档 ID 会变化；先记下旧 ID，
    // 索引完成后把任务里的引用替换成新 ID，避免知识库 / 会议纪要上下文丢失。
    let old_id = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::get_document_by_rel(&conn, &rel_path)?.map(|doc| doc.id)
    };
    let new_rel = workspace::rename_document(&root, &rel_path, &title)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc = db::get_document_by_rel(&conn, &new_rel)
        .or_else(|_| db::get_document_by_rel(&conn, &rel_path))?
        .ok_or_else(|| "重命名后文档索引更新失败".to_string())?;
    if let Some(old_id) = old_id {
        db::replace_context_doc_id(&conn, &old_id, &doc.id)?;
    }
    let _ = app.emit("documents-changed", json!({}));
    Ok(doc)
}

#[tauri::command]
fn update_document_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    tags: Vec<String>,
) -> Result<Document, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::update_document_tags(&root, &rel_path, &tags)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc =
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引更新失败".to_string())?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(doc)
}

#[tauri::command]
fn list_document_versions(
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<Vec<db::DocumentVersion>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_document_versions(&conn, &rel_path)
}

#[tauri::command]
fn read_document_version(state: State<'_, AppState>, version_id: i64) -> Result<String, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::read_document_version(&conn, version_id)?
        .ok_or_else(|| "历史版本不存在（可能已被清理）".to_string())
}

#[tauri::command]
fn restore_document_version(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    version_id: i64,
) -> Result<Document, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let content = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::read_document_version(&conn, version_id)?
            .ok_or_else(|| "历史版本不存在（可能已被清理）".to_string())?
    };
    // 回滚前同样把当前内容存为历史，误点是可撤销的
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        if let Some(doc) = db::get_document_by_rel(&conn, &rel_path)? {
            if let Ok(current) = workspace::read_document(&root, &rel_path) {
                let _ = db::record_document_version(&conn, &doc.id, &rel_path, &current);
            }
        }
    }
    workspace::save_document(&root, &rel_path, &content)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc =
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引更新失败".to_string())?;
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
fn rescan_documents(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<Document>, String> {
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

/// 任务可选的本地工作目录。落库前做存在性校验并统一成规范路径，
/// 否则同一个目录会因为 `C:\a` / `C:\a\` / 大小写不同而分成多个分类。
fn normalize_work_dir(raw: Option<String>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let path = PathBuf::from(trimmed);
    let meta = fs::metadata(&path).map_err(|_| format!("本地工作目录不存在：{trimmed}"))?;
    if !meta.is_dir() {
        return Err(format!("本地工作目录不是文件夹：{trimmed}"));
    }
    let canon = path
        .canonicalize()
        .map_err(|e| format!("读取本地工作目录失败：{e}"))?;
    // Windows 的 canonicalize 会带 \\?\ 前缀，直接展示给用户很别扭
    let text = canon.to_string_lossy().to_string();
    let text = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    };
    Ok(Some(text))
}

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
    let tags = db::normalize_tags(&input.tags.unwrap_or_default())?;
    let mut task = Task::new(
        title,
        input.description.unwrap_or_default().trim().to_string(),
        assigned_tool,
        input.auto_run.unwrap_or(false),
        doc_ids,
    );
    task.tags = tags;
    task.work_dir = normalize_work_dir(input.work_dir)?;
    Ok(task)
}

#[tauri::command]
fn list_tasks(
    state: State<'_, AppState>,
    limit: Option<i64>,
    offset: Option<i64>,
    keyword: Option<String>,
    status: Option<String>,
    work_dir: Option<String>,
) -> Result<db::TaskPage, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let status = status.filter(|s| !s.trim().is_empty() && s != "all");
    db::search_tasks(
        &conn,
        keyword.as_deref(),
        status.as_deref(),
        work_dir.as_deref(),
        limit.unwrap_or(100),
        offset.unwrap_or(0),
    )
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
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "created", "taskId": task.id }),
    );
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
fn delete_task(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?
            .ok_or_else(|| "任务不存在".to_string())
            .map(resolve_task_output)?;
        if state
            .running
            .lock()
            .map(|m| m.contains_key(&id))
            .unwrap_or(false)
        {
            return Err("任务正在执行，请先中止再删除".to_string());
        }
        let dir = runner::artifact_dir(&root, &task);
        if dir.exists() {
            let label = format!("task-{}", &task.id[..task.id.len().min(8)]);
            if let Err(e) = workspace::move_to_trash(&root, &dir, &label) {
                append_app_log(&root, &format!("任务 {} 产物移入回收站失败: {e}", task.id));
            }
        }
        db::delete_task(&conn, &id)?;
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "deleted", "taskId": id }),
    );
    Ok(())
}

#[tauri::command]
fn update_task(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    input: NewTaskDto,
) -> Result<Task, String> {
    let existing = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?
    };
    if existing.status == "running" {
        return Err("任务正在执行，无法编辑".to_string());
    }
    let mut updated = make_task(&state, input)?;
    updated.id = existing.id.clone();
    updated.status = existing.status.clone();
    updated.output_dir = existing.output_dir.clone();
    updated.progress = existing.progress;
    // 附件通过独立命令增删，编辑表单不会带上它们，这里必须原样保留，否则一改标题就丢附件
    updated.attachments = existing.attachments.clone();
    // 审核结论只对「当时那一版任务内容」有效：被驳回的任务（review_note 记录驳回原因）
    // 一旦被用户改写，旧原因已经过时，必须清空，否则列表会一直挂着上一轮的驳回提示。
    updated.review_note = None;
    updated.reviewed_at = None;
    updated.created_at = existing.created_at.clone();
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::update_task(&conn, &updated)?;
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "updated", "taskId": updated.id }),
    );
    Ok(updated)
}

// ------------------------------------------------------------------ 命令：附件

fn task_root(state: &AppState) -> Result<PathBuf, String> {
    Ok(state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone())
}

/// 追加附件：图片 / 文件会复制到 `data/attachments/<任务ID>/`，清单写回任务
#[tauri::command]
async fn save_task_attachments(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    files: Vec<attachments::AttachmentInput>,
) -> Result<db::Task, String> {
    if files.is_empty() {
        return Err("没有需要保存的附件".to_string());
    }
    let root = task_root(&state)?;
    let task = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
        if task.status == "running" {
            return Err("任务正在执行，请先中止再修改附件".to_string());
        }
        let (list, _saved) = attachments::add_attachments(&root, &id, &task.attachments, files)?;
        db::set_task_attachments(&conn, &id, &list)?;
        db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?
    };
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "attachments", "taskId": id }),
    );
    Ok(task)
}

#[tauri::command]
fn delete_task_attachment(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    attachment_id: String,
) -> Result<db::Task, String> {
    let root = task_root(&state)?;
    let task = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
        if task.status == "running" {
            return Err("任务正在执行，请先中止再修改附件".to_string());
        }
        let mut kept = Vec::new();
        for item in &task.attachments {
            if item.id == attachment_id {
                attachments::remove_attachment(&root, item);
            } else {
                kept.push(item.clone());
            }
        }
        if kept.len() == task.attachments.len() {
            return Err("附件不存在（可能已被删除）".to_string());
        }
        db::set_task_attachments(&conn, &id, &kept)?;
        db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?
    };
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "attachments", "taskId": id }),
    );
    Ok(task)
}

/// 读取附件用于预览：图片返回 data URL，文本返回原文
#[tauri::command]
async fn read_task_attachment(
    state: State<'_, AppState>,
    id: String,
    attachment_id: String,
) -> Result<String, String> {
    let root = task_root(&state)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
    let attachment = task
        .attachments
        .iter()
        .find(|item| item.id == attachment_id)
        .ok_or_else(|| "附件不存在".to_string())?;
    attachments::read_attachment(&root, attachment)
}

/// 把附件文件写进系统剪贴板，直接粘进 CLI / AI 客户端即可
#[tauri::command]
async fn copy_task_attachments(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<usize, String> {
    let root = task_root(&state)?;
    let task = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?
    };
    if task.attachments.is_empty() {
        return Err("该任务没有附件".to_string());
    }
    let paths: Vec<PathBuf> = task
        .attachments
        .iter()
        .map(|item| attachments::absolute_path(&root, item))
        .filter(|path| path.exists())
        .collect();
    if paths.is_empty() {
        return Err("附件文件已丢失，请重新上传".to_string());
    }
    // 非 Windows 系统不支持剪贴板文件对象，退化为路径文本，保证按钮在各平台都可用
    if let Err(err) = attachments::copy_files_to_clipboard(&paths, None) {
        let text = paths
            .iter()
            .map(|path| path.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        use tauri_plugin_clipboard_manager::ClipboardExt;
        app.clipboard()
            .write_text(text)
            .map_err(|e| format!("{err}；写入文本也失败: {e}"))?;
    }
    Ok(paths.len())
}

// ------------------------------------------------------------------ 命令：批量导入

/// 批量导入本地文件 / 目录到知识库或会议中心
#[tauri::command]
async fn import_documents(
    app: AppHandle,
    state: State<'_, AppState>,
    doc_type: String,
    paths: Vec<String>,
    tags: Option<Vec<String>>,
) -> Result<import::ImportResult, String> {
    let root = task_root(&state)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let result =
        import::import_documents(&conn, &root, &doc_type, &paths, &tags.unwrap_or_default())?;
    drop(conn);
    let _ = app.emit(
        "documents-changed",
        json!({ "reason": "imported", "count": result.imported.len() }),
    );
    Ok(result)
}

#[tauri::command]
fn list_tags(state: State<'_, AppState>) -> Result<Vec<db::TagInfo>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_tags(&conn)
}

#[tauri::command]
fn create_tag(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<db::TagInfo, String> {
    let tag = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::create_tag(&conn, &name)?
    };
    let _ = app.emit("tags-changed", json!({ "reason": "created" }));
    Ok(tag)
}

/// 删除标签会同时把它从所有任务上摘掉，返回受影响的任务数
#[tauri::command]
fn delete_tag(app: AppHandle, state: State<'_, AppState>, name: String) -> Result<i64, String> {
    let touched = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_tag(&conn, &name)?
    };
    let _ = app.emit("tags-changed", json!({ "reason": "deleted" }));
    if touched > 0 {
        let _ = app.emit("tasks-changed", json!({ "reason": "tags-deleted" }));
    }
    Ok(touched)
}

#[tauri::command]
fn list_task_runs(state: State<'_, AppState>, id: String) -> Result<Vec<db::TaskRun>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_task_runs(&conn, &id)
}

#[tauri::command]
fn list_task_artifacts(
    state: State<'_, AppState>,
    id: String,
) -> Result<runner::ArtifactListing, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
    runner::list_artifacts(&root, &resolve_task_output(task))
}

#[tauri::command]
fn read_task_artifact(
    state: State<'_, AppState>,
    id: String,
    rel_path: String,
) -> Result<String, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
    runner::read_artifact(&root, &resolve_task_output(task), &rel_path)
}

#[tauri::command]
fn review_task(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    approved: bool,
    note: Option<String>,
) -> Result<(), String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let note = note.unwrap_or_default().trim().to_string();
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
        if task.status != "waiting_review" {
            return Err(format!("任务状态为 {}，当前不可审核", task.status));
        }
        db::apply_review(&conn, &id, approved, &note)?;
        let task = resolve_task_output(task);
        let dir = runner::artifact_dir(&root, &task);
        let _ = fs::create_dir_all(&dir);
        let content = format!(
            "# 任务审核\n\n- 结论：{}\n- 审核时间：{}\n- 备注：{}\n",
            if approved { "通过" } else { "打回" },
            db::now_string(),
            if note.is_empty() {
                "（无）"
            } else {
                note.as_str()
            }
        );
        let _ = fs::write(dir.join("REVIEW.md"), content);
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": if approved { "approved" } else { "rejected" }, "taskId": id }),
    );
    Ok(())
}

#[tauri::command]
fn search_documents(
    state: State<'_, AppState>,
    keyword: String,
    doc_type: Option<String>,
) -> Result<Vec<db::DocumentHit>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::search_documents(&conn, &keyword, doc_type.as_deref())
}

#[tauri::command]
fn get_scheduler_status(state: State<'_, AppState>) -> SchedulerStatus {
    state
        .scheduler_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

#[tauri::command]
fn list_trash(state: State<'_, AppState>) -> Result<Vec<workspace::TrashItem>, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::list_trash(&root)
}

#[tauri::command]
fn restore_trash_item(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<String, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let dest = workspace::restore_trash_item(&root, &name)?;
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let _ = workspace::sync_documents(&conn, &root);
    }
    let _ = app.emit("documents-changed", json!({}));
    Ok(dest.to_string_lossy().to_string())
}

#[tauri::command]
fn empty_trash(state: State<'_, AppState>) -> Result<usize, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::empty_trash(&root)
}

#[tauri::command]
fn open_trash_dir(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .join("trash");
    fs::create_dir_all(&root).map_err(|e| format!("创建回收站目录失败: {e}"))?;
    app.opener()
        .open_path(root.to_string_lossy().to_string(), None::<String>)
        .map_err(|e| format!("打开回收站失败: {e}"))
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
    runner::abort_task(&state.db, &state.running, &id)?;
    let _ = app.emit("tasks-changed", json!({ "reason": "abort", "taskId": id }));
    Ok(())
}

#[tauri::command]
fn complete_desktop_task(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    summary: Option<String>,
) -> Result<(), String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    runner::complete_desktop_task(
        &state.db,
        &state.running,
        &root,
        &id,
        &summary.unwrap_or_default(),
    )?;
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "desktop-complete", "taskId": id }),
    );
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
    Ok(runner::read_task_log(&root, &resolve_task_output(task)))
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
        // 没有额度规则时，说明当前卡片的数据边界，避免把 0 误读成「额度充足」
        let base_message = if tool.quota.is_none() {
            if tool.mode == "desktop" {
                "桌面工具不采集本地用量，仅统计派发次数".to_string()
            } else {
                "未配置额度规则，仅统计派发用量".to_string()
            }
        } else {
            check.message
        };
        let message = if summary.unknown_logs_month > 0 {
            format!(
                "{}（本月 {} 次执行未取到用量）",
                base_message, summary.unknown_logs_month
            )
        } else {
            base_message
        };
        result.push(ToolQuotaDto {
            key: key.clone(),
            name: tool.name.clone(),
            mode: tool.mode.clone(),
            quota_type: tool.quota.as_ref().map(|q| q.quota_type.clone()),
            level: check.level,
            ratio: check.ratio,
            message,
            calls_5h: summary.calls_5h,
            calls_today: summary.calls_today,
            calls_month: summary.calls_month,
            input_tokens_month: summary.input_tokens_month,
            output_tokens_month: summary.output_tokens_month,
            cost_month: summary.cost_month,
            unknown_logs_month: summary.unknown_logs_month,
            warn_threshold: tool.quota.as_ref().map(|q| q.warn_threshold).unwrap_or(0.8),
            usage_aggregate: tool
                .usage_aggregate
                .clone()
                .unwrap_or_else(|| "last".to_string()),
            last_log_at: summary.last_log_at,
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

/// 人工校准额度流水：写入一条 request_count=0、usage_source=manual 的记录
#[tauri::command]
fn adjust_quota_usage(
    state: State<'_, AppState>,
    tool_key: String,
    input_tokens: i64,
    output_tokens: i64,
    cost_usd: f64,
) -> Result<Vec<ToolQuotaDto>, String> {
    if input_tokens < 0 || output_tokens < 0 || cost_usd < 0.0 {
        return Err("校准数值不能为负数".to_string());
    }
    if input_tokens == 0 && output_tokens == 0 && cost_usd == 0.0 {
        return Err("请至少填写一项校准数值".to_string());
    }
    {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?;
        if !bundle.tools.tools.contains_key(&tool_key) {
            return Err(format!("工具配置不存在: {tool_key}"));
        }
    }
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::add_quota_log(
            &conn,
            &tool_key,
            None,
            input_tokens,
            output_tokens,
            cost_usd,
            0,
            "manual",
        )?;
    }
    quota_overview(&state)
}

/// 探测到的启动目标：真实路径 + 实际唤起方式。
struct ProbeTarget {
    path: String,
    launcher: &'static str,
}

/// 按命令名解析真实可执行文件。
///
/// 旧实现直接取 `command -v` 的第一行，如果用户在 zsh 里把 codex 定义成了
/// 带代理环境的 shell 函数，得到的是函数名而不是文件路径，结果既无法校验
/// 也存在误报。这里要求结果必须是真实文件，并补查 whence / type -P。
async fn resolve_command_path(executable: &str) -> Option<String> {
    let trimmed = executable.trim();
    if trimmed.is_empty() {
        return None;
    }

    #[cfg(not(target_os = "windows"))]
    if let Some(path) = runner::locate_executable(trimmed) {
        return Some(path.to_string_lossy().to_string());
    }

    let line = if cfg!(target_os = "windows") {
        format!("where {trimmed}")
    } else {
        format!(
            "command -v {trimmed} 2>/dev/null; whence -p {trimmed} 2>/dev/null; type -P {trimmed} 2>/dev/null"
        )
    };
    let mut cmd = runner::shell_command(&line);
    let output = match tokio::time::timeout(Duration::from_secs(6), cmd.output()).await {
        Ok(Ok(output)) if output.status.success() => output,
        _ => return None,
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && Path::new(line).is_file())
        .map(str::to_string)
}

/// 解析工具的真实启动目标。
///
/// 桌面工具在 macOS 上通常写成应用名（workbuddy / trae-cn）或 .app 内部路径，
/// 它们既不是 PATH 命令也不是普通文件，必须先按 .app 包匹配，否则监控页会
/// 把已安装的桌面应用误报成「未安装」；反之，桌面工具配置成 codex 这类
/// CLI 时也要如实标记为「经命令行唤起」，不能谎称桌面应用已安装。
async fn resolve_probe_target(executable: &str, mode: &str) -> Option<ProbeTarget> {
    let trimmed = executable.trim();
    if trimmed.is_empty() {
        return None;
    }

    #[cfg(target_os = "macos")]
    {
        let direct = Path::new(trimmed);
        // 配置成 /Applications/X.app 或 X.app/Contents/MacOS/X
        if let Some(app) = runner::app_bundle_from_path(direct) {
            return Some(ProbeTarget {
                path: app.to_string_lossy().to_string(),
                launcher: "app",
            });
        }
        if direct
            .extension()
            .map(|ext| ext.eq_ignore_ascii_case("app"))
            .unwrap_or(false)
            && direct.exists()
        {
            return Some(ProbeTarget {
                path: direct.to_string_lossy().to_string(),
                launcher: "app",
            });
        }
        if mode == "desktop" {
            if let Some(app) = runner::find_macos_app(trimmed) {
                return Some(ProbeTarget {
                    path: app.to_string_lossy().to_string(),
                    launcher: "app",
                });
            }
        }
    }

    if Path::new(trimmed).is_file() {
        return Some(ProbeTarget {
            path: trimmed.to_string(),
            launcher: if mode == "desktop" { "path" } else { "cli" },
        });
    }

    resolve_command_path(trimmed).await.map(|path| ProbeTarget {
        path,
        launcher: "cli",
    })
}

/// 读取 macOS 应用包版本号：优先解析 Info.plist（XML），
/// 二进制 plist 再交给系统工具 defaults 读取。
#[cfg(target_os = "macos")]
fn macos_app_version(app: &Path) -> Option<String> {
    let plist = app.join("Contents").join("Info.plist");
    if let Ok(text) = fs::read_to_string(&plist) {
        if let Some(version) = plist_string(&text, "CFBundleShortVersionString") {
            return Some(version);
        }
        if let Some(version) = plist_string(&text, "CFBundleVersion") {
            return Some(version);
        }
    }
    let output = std::process::Command::new("/usr/bin/defaults")
        .arg("read")
        .arg(plist.to_string_lossy().to_string())
        .arg("CFBundleShortVersionString")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!version.is_empty()).then_some(version)
}

#[cfg(target_os = "macos")]
fn plist_string(text: &str, key: &str) -> Option<String> {
    let marker = format!("<key>{key}</key>");
    let index = text.find(&marker)?;
    let rest = &text[index + marker.len()..];
    let start = rest.find("<string>")? + "<string>".len();
    let end = rest[start..].find("</string>")? + start;
    let value = rest[start..end].trim().to_string();
    (!value.is_empty()).then_some(value)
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
        let target = resolve_probe_target(&executable, &mode).await;
        let found = target.is_some();
        let (path, launcher, mut version) = match target {
            Some(target) => {
                #[cfg(target_os = "macos")]
                let version = if target.launcher == "app" {
                    macos_app_version(Path::new(&target.path))
                } else {
                    None
                };
                #[cfg(not(target_os = "macos"))]
                let version = None;
                (
                    Some(target.path),
                    Some(target.launcher.to_string()),
                    version,
                )
            }
            None => (None, None, None),
        };
        // 应用包读不到版本时，桌面工具若实际是 CLI 唤起，仍可用 --version 补全
        if found && version.is_none() && launcher.as_deref() != Some("app") {
            version = probe_version(&executable).await;
        }
        result.push(ToolProbeDto {
            key,
            name,
            mode,
            executable,
            found,
            version,
            path,
            launcher,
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
        let mut guard = state.config.write().map_err(|_| "配置不可用".to_string())?;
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
    let bundle = config::update_scheduler(&root, enabled, interval_seconds, max_concurrency)?;
    {
        let mut guard = state.config.write().map_err(|_| "配置不可用".to_string())?;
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
    let _ = db::reset_interrupted_tasks(&new_conn);
    config::save_client_workspace(&new_root)?;

    {
        let mut guard = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        *guard = new_conn;
    }
    {
        let mut guard = state.config.write().map_err(|_| "配置不可用".to_string())?;
        *guard = bundle;
    }

    // 新工作区里可能还有上一条进程留在桌面 AI / MCP 客户端执行的任务，同样接管
    {
        let sink: Arc<dyn EventSink> = Arc::new(AppSink { app: app.clone() });
        runner::adopt_external_runs(&new_root, &state.db, &state.running, &sink);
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

// ------------------------------------------------------------------ 命令：启动行为

#[tauri::command]
fn get_autostart_enabled(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch()
        .is_enabled()
        .map_err(|e| format!("读取开机自启状态失败: {e}"))
}

#[tauri::command]
fn set_autostart_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    if enabled {
        manager
            .enable()
            .map_err(|e| format!("启用开机自启失败: {e}"))?;
    } else {
        manager
            .disable()
            .map_err(|e| format!("关闭开机自启失败: {e}"))?;
    }
    manager
        .is_enabled()
        .map_err(|e| format!("读取开机自启状态失败: {e}"))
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
            "worksinan": {
                "url": url
            }
        }
    });
    Ok(McpSnippetDto {
        url: url.clone(),
        json: serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?,
        cli: format!("claude mcp add --transport http worksinan {url}"),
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
            config_dir.join("Claude").join("claude_desktop_config.json"),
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
    let entry =
        if lower.contains("antigravity") || lower.contains("windsurf") || lower.contains(".gemini")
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
            .insert("worksinan".to_string(), entry);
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
        // 单实例：重复启动时聚焦已有窗口，避免两个调度器争抢同一个数据库和 MCP 端口
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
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
            update_task,
            delete_task,
            save_task_attachments,
            delete_task_attachment,
            read_task_attachment,
            copy_task_attachments,
            import_documents,
            list_tags,
            create_tag,
            delete_tag,
            dispatch_task,
            abort_task,
            complete_desktop_task,
            get_task_log,
            list_task_runs,
            list_task_artifacts,
            read_task_artifact,
            review_task,
            search_documents,
            rename_document,
            update_document_tags,
            list_document_versions,
            read_document_version,
            restore_document_version,
            get_scheduler_status,
            list_trash,
            restore_trash_item,
            empty_trash,
            open_trash_dir,
            get_quota_overview,
            reset_quota,
            list_quota_logs,
            adjust_quota_usage,
            probe_tools,
            get_tools_yaml,
            save_tools_yaml_text,
            update_scheduler_settings,
            set_workspace,
            get_autostart_enabled,
            set_autostart_enabled,
            get_mcp_status,
            restart_mcp_server,
            mcp_config_snippet,
            detect_mcp_clients,
            write_mcp_config_file
        ])
        .run(tauri::generate_context!())
        .expect("启动 WorkSinan 失败");
}
