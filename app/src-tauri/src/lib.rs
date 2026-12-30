#![recursion_limit = "256"]

pub mod advisor;
pub mod appearance;
pub mod attachments;
pub mod chat_orchestrator;
pub mod cloud_llm;
pub mod commands;
pub mod config;
pub mod db;
pub mod goal_engine;
pub mod im_push;
pub mod import;
mod knowledge;
pub mod logging;
pub mod mcp;
pub mod memory;
pub mod projects;
pub mod quick_chat;
pub mod runner;
pub mod scheduler;
pub mod sop_distill;
pub mod task_io;
pub mod traffic_gateway;
pub mod traffic_monitor;
pub mod tunnel;
pub mod upgrade;
pub mod watch_folders;
pub mod workspace;
pub mod workspace_sync;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::json;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::config::ConfigBundle;
use crate::mcp::{McpShared, McpStatus};
use crate::runner::{EventSink, RunningProc};
use crate::scheduler::SchedulerStatus;

// ------------------------------------------------------------------ 事件出口

pub(crate) struct AppSink {
    pub(crate) app: AppHandle,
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
        let im_cfg_opt = self
            .app
            .try_state::<AppState>()
            .and_then(|st| st.config.read().ok().map(|b| b.tools.im_push.clone()));
        if let Some(im_cfg) = im_cfg_opt {
            if im_push::should_push_notification(&im_cfg, title) {
                let t = title.to_string();
                let b = body.to_string();
                tauri::async_runtime::spawn(async move {
                    let _ = im_push::send_im_push(&im_cfg, &t, &b).await;
                });
            }
        }
    }

    fn output_changed(&self, task_id: &str) {
        let _ = self.app.emit("task-output", json!({ "taskId": task_id }));
    }

    fn chat_message_created(&self, message: &db::ChatMessage) {
        let _ = self.app.emit("chat-message-created", message);
    }

    fn chat_message_updated(&self, message: &db::ChatMessage) {
        let _ = self.app.emit("chat-message-updated", message);
    }

    fn clipboard(&self, text: &str) {
        use tauri_plugin_clipboard_manager::ClipboardExt;
        let _ = self.app.clipboard().write_text(text);
    }

    fn appearance_updated(&self, payload: &serde_json::Value) {
        let _ = self.app.emit("appearance-updated", payload);
    }
}

// ------------------------------------------------------------------ 应用状态

pub struct AppState {
    pub(crate) db: Arc<Mutex<Connection>>,
    pub(crate) config: Arc<RwLock<ConfigBundle>>,
    pub(crate) running: Arc<Mutex<HashMap<String, RunningProc>>>,
    pub(crate) watcher: Arc<Mutex<Option<notify::RecommendedWatcher>>>,
    pub(crate) ext_watcher: Arc<Mutex<Option<notify::RecommendedWatcher>>>,
    pub(crate) mcp_status: Arc<Mutex<McpStatus>>,
    pub(crate) mcp_shutdown: Arc<Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    pub(crate) mcp_task: Arc<Mutex<Option<tauri::async_runtime::JoinHandle<()>>>>,
    pub(crate) scheduler_status: Arc<Mutex<SchedulerStatus>>,
    pub(crate) import_cancel_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub(crate) active_imports: Arc<AtomicUsize>,
    pub(crate) tunnel: Arc<Mutex<tunnel::TunnelRuntime>>,
    pub(crate) quick_chat_cancels: Arc<Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>>,
    pub(crate) traffic_monitor: Arc<Mutex<traffic_monitor::TrafficMonitorState>>,
    pub(crate) gateway_config: Arc<RwLock<traffic_gateway::GatewayConfig>>,
    pub(crate) gateway_runtime: Arc<Mutex<traffic_gateway::GatewayRuntimeState>>,
    pub(crate) gateway_status: Arc<Mutex<traffic_gateway::GatewayStatusDto>>,
    pub(crate) gateway_shutdown: Arc<Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    pub(crate) gateway_task: Arc<Mutex<Option<tauri::async_runtime::JoinHandle<()>>>>,
}

fn ensure_quick_capture_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(win) = app.get_webview_window("quick-capture") {
        return Ok(win);
    }
    // 延迟按需创建悬浮透明窗口，避免启动期在 Windows WebView2 同时初始化双控制器引发白屏卡死
    WebviewWindowBuilder::new(
        app,
        "quick-capture",
        WebviewUrl::App("index.html?window=quick-capture".into()),
    )
    .title("WorkSinan 快捷提问与待办")
    .inner_size(720.0, 540.0)
    .min_inner_size(520.0, 380.0)
    .center()
    .resizable(true)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .disable_drag_drop_handler()
    .visible(false)
    .build()
    .map_err(|e| format!("创建悬浮快记窗口失败: {e}"))
}

// Windows 的 WebView2 创建需要主线程继续处理消息，命令和原生事件都不能在回调内同步等待。
async fn toggle_quick_capture_window(app: AppHandle) -> Result<bool, String> {
    static TOGGLE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = TOGGLE.lock().await;
    tauri::async_runtime::spawn_blocking(move || toggle_quick_capture_inner(&app))
        .await
        .map_err(|e| format!("悬浮助手窗口任务失败: {e}"))?
}

fn request_quick_capture(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = toggle_quick_capture_window(app).await {
            logging::append_app_log(
                &config::load_client_workspace(),
                &format!("[quick-capture] {e}"),
            );
        }
    });
}

fn toggle_quick_capture_inner(app: &AppHandle) -> Result<bool, String> {
    let win = ensure_quick_capture_window(app)?;
    let visible = win
        .is_visible()
        .map_err(|e| format!("读取悬浮助手窗口状态失败: {e}"))?;
    if visible {
        win.hide().map_err(|e| format!("隐藏悬浮助手失败: {e}"))?;
        Ok(false)
    } else {
        let _ = win.center();
        win.show().map_err(|e| format!("显示悬浮助手失败: {e}"))?;
        win.set_focus()
            .map_err(|e| format!("聚焦悬浮助手失败: {e}"))?;
        let _ = app.emit("quick-capture-opened", json!({}));
        Ok(true)
    }
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "需要 Windows 桌面、WebView2 和已构建的前端"]
fn quick_capture_window_smoke() {
    let mut context = tauri::generate_context!();
    context
        .config_mut()
        .identifier
        .push_str(".quick-capture-test");
    context.config_mut().app.windows.clear();
    let app = tauri::Builder::default()
        .any_thread()
        .build(context)
        .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_return(move |app, event| {
        if !matches!(event, tauri::RunEvent::Ready) {
            return;
        }
        let app = app.clone();
        let tx = tx.clone();
        tauri::async_runtime::spawn(async move {
            let result = async {
                for expected in [true, false, true] {
                    let shown = commands::system::toggle_quick_capture(app.clone()).await?;
                    let win = app
                        .get_webview_window("quick-capture")
                        .ok_or("窗口未创建")?;
                    if shown != expected || win.is_visible().map_err(|e| e.to_string())? != expected
                    {
                        return Err("悬浮助手可见性错误".to_string());
                    }
                    // WebView2 显示窗口后才会异步完成首次导航。
                    let deadline = std::time::Instant::now() + Duration::from_secs(5);
                    loop {
                        let url = win.url().map_err(|e| e.to_string())?;
                        if url.query() == Some("window=quick-capture") {
                            break;
                        }
                        if std::time::Instant::now() >= deadline {
                            return Err(format!("悬浮助手页面路由错误: {url}"));
                        }
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
                Ok(())
            }
            .await;
            tx.send(result).unwrap();
            app.exit(0);
        });
    });
    rx.recv().unwrap().unwrap();
}

pub(crate) fn hide_quick_capture_window(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("quick-capture") {
        let _ = win.hide();
    }
    Ok(())
}

pub(crate) fn apply_quick_capture_shortcut(
    app: &AppHandle,
    enabled: bool,
    shortcut_str: &str,
) -> Result<(), String> {
    use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

    let manager = app.global_shortcut();
    let _ = manager.unregister_all();
    if !enabled {
        return Ok(());
    }
    let shortcut: Shortcut = shortcut_str
        .trim()
        .parse()
        .map_err(|e| format!("快捷键格式无效（{shortcut_str}）: {e}"))?;
    manager
        .on_shortcut(shortcut, |app_handle, _shortcut, event| {
            if event.state() == ShortcutState::Pressed {
                request_quick_capture(app_handle);
            }
        })
        .map_err(|e| format!("注册全局快捷键失败（可能与其他应用冲突）: {e}"))?;
    Ok(())
}

fn setup_tray(app: &AppHandle) -> Result<(), String> {
    let quick = MenuItem::with_id(
        app,
        "quick-capture",
        "快捷提问 / 悬浮快记",
        true,
        None::<&str>,
    )
    .map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)
        .map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let quit = MenuItem::with_id(app, "quit", "退出 WorkSinan", true, None::<&str>)
        .map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let menu = Menu::with_items(app, &[&quick, &show, &quit])
        .map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png"))
        .map_err(|e| format!("加载托盘图标失败: {e}"))?;

    TrayIconBuilder::with_id("worksinan-tray")
        .icon(icon)
        .tooltip("WorkSinan")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "quick-capture" => {
                request_quick_capture(app);
            }
            "show" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            "quit" => {
                if let Some(st) = app.try_state::<AppState>() {
                    tunnel::stop_cloudflare_tunnel(&st.tunnel);
                    if let Ok(mut guard) = st.gateway_shutdown.lock() {
                        if let Some(tx) = guard.take() {
                            let _ = tx.send(true);
                        }
                    }
                }
                app.exit(0);
            }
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

fn launch_mcp(app: &AppHandle, state: &AppState) -> tokio::sync::oneshot::Receiver<()> {
    let (tx, mut rx) = tokio::sync::watch::channel(false);
    if let Ok(mut guard) = state.mcp_shutdown.lock() {
        *guard = Some(tx);
    }
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let shared = Arc::new(McpShared {
        db: state.db.clone(),
        cfg: state.config.clone(),
        running: state.running.clone(),
        sink: Arc::new(AppSink { app: app.clone() }),
    });
    let status = state.mcp_status.clone();
    let app_handle = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        mcp::serve_with_ready(
            shared,
            status.clone(),
            async move {
                let _ = rx.changed().await;
            },
            Some(ready_tx),
        )
        .await;
        let snapshot = status.lock().map(|s| s.clone()).unwrap_or_default();
        let _ = app_handle.emit("mcp-status-changed", snapshot);
    });
    if let Ok(mut guard) = state.mcp_task.lock() {
        *guard = Some(handle);
    }
    ready_rx
}

pub(crate) async fn restart_mcp(app: &AppHandle, state: &AppState) -> Result<(), String> {
    if let Ok(mut guard) = state.mcp_shutdown.lock() {
        if let Some(tx) = guard.take() {
            let _ = tx.send(true);
        }
    }
    let old_handle = state
        .mcp_task
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    if let Some(handle) = old_handle {
        let _ = tokio::time::timeout(Duration::from_secs(3), handle).await;
    }
    let ready_rx = launch_mcp(app, state);
    let _ = tokio::time::timeout(Duration::from_secs(5), ready_rx).await;
    let ext_servers = state
        .config
        .read()
        .map(|b| b.tools.external_mcp_servers.clone())
        .unwrap_or_default();
    let ext_statuses = mcp::global_external_registry()
        .reload_from_config(&ext_servers)
        .await;
    let _ = app.emit("external-mcp-status-changed", ext_statuses);
    Ok(())
}

pub(crate) fn launch_traffic_gateway(state: &AppState) -> tokio::sync::oneshot::Receiver<()> {
    let (tx, mut rx) = tokio::sync::watch::channel(false);
    if let Ok(mut guard) = state.gateway_shutdown.lock() {
        *guard = Some(tx);
    }
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let shared = Arc::new(traffic_gateway::GatewayShared::new(
        state.gateway_config.clone(),
        state.gateway_runtime.clone(),
    ));
    let status = state.gateway_status.clone();
    let handle = tauri::async_runtime::spawn(async move {
        traffic_gateway::serve_with_ready(
            shared,
            status,
            async move {
                let _ = rx.changed().await;
            },
            Some(ready_tx),
        )
        .await;
    });
    if let Ok(mut guard) = state.gateway_task.lock() {
        *guard = Some(handle);
    }
    ready_rx
}

pub(crate) async fn stop_traffic_gateway_inner(state: &AppState) {
    if let Ok(mut guard) = state.gateway_shutdown.lock() {
        if let Some(tx) = guard.take() {
            let _ = tx.send(true);
        }
    }
    let old_handle = state
        .gateway_task
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    if let Some(handle) = old_handle {
        let _ = tokio::time::timeout(Duration::from_secs(3), handle).await;
    }
    if let Ok(mut st) = state.gateway_status.lock() {
        st.running = false;
        st.started_at = None;
    }
}

pub(crate) async fn restart_traffic_gateway(state: &AppState) -> traffic_gateway::GatewayStatusDto {
    stop_traffic_gateway_inner(state).await;
    let ready_rx = launch_traffic_gateway(state);
    let _ = tokio::time::timeout(Duration::from_secs(5), ready_rx).await;
    state
        .gateway_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

// ------------------------------------------------------------------ 初始化

fn init_app(app: &AppHandle) -> Result<(), String> {
    let root = config::load_client_workspace();
    upgrade::confirm_and_backup(app, &root)?;
    config::ensure_layout(&root)?;
    logging::append_app_log(&root, "[startup] 开始初始化 WorkSinan");
    config::save_client_workspace(&root)?;
    let bundle = config::load_config(&root)?;
    let host = config::sanitize_mcp_host(&bundle.tools.mcp_server.host);
    let port = bundle.tools.mcp_server.port;

    let db_path = root.join("data").join("work_assistant.db");
    let conn = match db::init(&db_path) {
        Ok(conn) => conn,
        Err(e) => {
            logging::append_app_log(&root, &format!("[startup] 数据库初始化失败: {e}"));
            // 启动阶段失败时用原生对话框提示，避免用户只看到闪退
            use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
            app.dialog()
                .message(format!(
                    "数据库初始化失败，请停止使用并核对升级前备份。\n\n{e}\n\n数据库位置：\n{}\n\n如需恢复，可使用同目录下的 .bak-时间戳 备份文件。",
                    db_path.display()
                ))
                .title("WorkSinan 启动失败")
                .kind(MessageDialogKind::Error)
                .blocking_show();
            return Err(e);
        }
    };
    workspace::sync_documents(&conn, &root)?;
    if let Err(e) = db::seed_default_employees(&conn, true) {
        logging::append_app_log(&root, &format!("[startup] 初始化内置数字员工失败: {e}"));
    }
    if let Err(e) = db::seed_default_chat_group(&conn) {
        logging::append_app_log(&root, &format!("[startup] 初始化默认聊天群组失败: {e}"));
    }
    let _ = db::reset_interrupted_chat_messages(&conn);
    let _ = db::reset_interrupted_quick_chat_messages(&conn);
    if let Ok(count) = db::reset_interrupted_tasks(&conn) {
        if count > 0 {
            logging::append_app_log(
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
        ext_watcher: Arc::new(Mutex::new(None)),
        mcp_status: Arc::new(Mutex::new(McpStatus {
            running: false,
            url: format!("http://{host}:{port}/mcp"),
            error: None,
            started_at: None,
        })),
        mcp_shutdown: Arc::new(Mutex::new(None)),
        mcp_task: Arc::new(Mutex::new(None)),
        scheduler_status: Arc::new(Mutex::new(SchedulerStatus::default())),
        import_cancel_flags: Arc::new(Mutex::new(HashMap::new())),
        active_imports: Arc::new(AtomicUsize::new(0)),
        tunnel: Arc::new(Mutex::new(tunnel::TunnelRuntime::default())),
        quick_chat_cancels: Arc::new(Mutex::new(HashMap::new())),
        traffic_monitor: Arc::new(Mutex::new(traffic_monitor::TrafficMonitorState::default())),
        gateway_config: Arc::new(RwLock::new(traffic_gateway::load_gateway_config(&root))),
        gateway_runtime: Arc::new(Mutex::new(traffic_gateway::GatewayRuntimeState::default())),
        gateway_status: Arc::new(Mutex::new({
            let gw = traffic_gateway::load_gateway_config(&root);
            traffic_gateway::GatewayStatusDto {
                running: false,
                host: gw.host.clone(),
                port: gw.port,
                base_url: format!("http://{}:{}", gw.host, gw.port),
                error: None,
                started_at: None,
            }
        })),
        gateway_shutdown: Arc::new(Mutex::new(None)),
        gateway_task: Arc::new(Mutex::new(None)),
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
        logging::append_app_log(
            &root,
            &format!("[startup] 已接管 {adopted} 个仍在外部执行的任务"),
        );
    }
    setup_tray(app)?;
    drop(launch_mcp(app, &state));
    {
        let ext_servers = state
            .config
            .read()
            .map(|b| b.tools.external_mcp_servers.clone())
            .unwrap_or_default();
        if !ext_servers.is_empty() {
            let app_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let statuses = mcp::global_external_registry()
                    .reload_from_config(&ext_servers)
                    .await;
                let _ = app_handle.emit("external-mcp-status-changed", statuses);
            });
        }
    }
    let auto_start_gw = state
        .gateway_config
        .read()
        .map(|c| c.auto_start)
        .unwrap_or(false);
    if auto_start_gw {
        drop(launch_traffic_gateway(&state));
    }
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
        state.active_imports.clone(),
    ) {
        logging::append_app_log(&root, &format!("[watcher] 启动会议目录监听失败: {e}"));
    }
    if let Err(e) = watch_folders::reload_external_watchers(
        app.clone(),
        state.db.clone(),
        state.config.clone(),
        state.ext_watcher.clone(),
    ) {
        logging::append_app_log(&root, &format!("[watch-folders] 启动外部目录监听失败: {e}"));
    }
    let qc_cfg = state
        .config
        .read()
        .map(|b| b.tools.quick_capture.clone())
        .unwrap_or_default();
    if let Err(e) = apply_quick_capture_shortcut(app, qc_cfg.enabled, &qc_cfg.shortcut) {
        logging::append_app_log(&root, &format!("[quick-capture] 注册全局快捷键失败: {e}"));
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
    logging::append_app_log(&root, "WorkSinan 启动完成");
    Ok(())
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
        // 忽略保存的 VISIBLE 标志，避免 window-state 在初始化完成前强制弹出空白窗口
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::all()
                        & !tauri_plugin_window_state::StateFlags::VISIBLE,
                )
                .build(),
        )
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(|app| {
            if let Err(e) = init_app(app.handle()) {
                let root = config::load_client_workspace();
                logging::append_app_log(&root, &format!("[startup] 启动初始化失败: {e}"));
                return Err(e.into());
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = window.hide();
            }
            tauri::WindowEvent::Focused(false) if window.label() == "quick-capture" => {
                let hide_on_blur = window
                    .app_handle()
                    .try_state::<AppState>()
                    .and_then(|st| {
                        st.config
                            .read()
                            .ok()
                            .map(|b| b.tools.quick_capture.hide_on_blur)
                    })
                    .unwrap_or(false);
                if hide_on_blur {
                    let _ = window.hide();
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::system::get_bootstrap,
            commands::system::get_app_appearance,
            commands::system::sync_app_appearance,
            commands::system::open_workspace_dir,
            commands::system::open_output_dir,
            commands::delivery_export::conditional::conditional_delivery,
            knowledge::knowledge_action,
            knowledge::kb_refresh_site,
            commands::docs::open_document,
            commands::docs::list_documents,
            commands::docs::read_document_content,
            commands::docs::create_document,
            commands::docs::save_document,
            commands::docs::delete_document,
            commands::docs::rescan_documents,
            commands::docs::extract_todos,
            commands::chat::list_chat_topics,
            commands::chat::create_chat_topic,
            commands::chat::preview_chat_forward,
            commands::chat::confirm_chat_forward,
            commands::team_report::team_report,
            commands::recovery::task_recovery,
            commands::recovery::resolve_task_recovery,
            commands::chat::set_chat_topic_archived,
            projects::meeting_tasks,
            projects::unbind_source,
            projects::list_projects,
            projects::create_project,
            projects::configure_project,
            projects::workspace_overview,
            projects::assign_projects,
            projects::assign_goal,
            projects::archive_project,
            projects::restore_project,
            projects::project_documents,
            projects::assign_document,
            projects::share_document,
            projects::list_grants,
            projects::compare_grant,
            projects::tasks_by_id,
            projects::waive_and_run,
            projects::cancel_work,
            commands::delivery_export::export_deliveries,
            commands::delivery_export::delivery_files,
            commands::tasks::edit_task_field,
            commands::tasks::list_tasks,
            commands::tasks::create_task,
            commands::tasks::create_tasks_from_todos,
            commands::tasks::export_tasks,
            commands::tasks::import_tasks,
            commands::tasks::update_task,
            commands::tasks::delete_task,
            commands::tasks::save_task_attachments,
            commands::tasks::delete_task_attachment,
            commands::tasks::read_task_attachment,
            commands::tasks::copy_task_attachments,
            commands::docs::import_documents,
            commands::docs::cancel_import,
            commands::docs::scan_duplicate_documents,
            commands::docs::deduplicate_documents,
            commands::docs::extract_archive_document,
            commands::tasks::list_tags,
            commands::tasks::create_tag,
            commands::tasks::delete_tag,
            commands::tasks::dispatch_task,
            commands::tasks::rerun_task,
            commands::tasks::abort_task,
            commands::tasks::complete_desktop_task,
            commands::tasks::get_task_log,
            commands::tasks::get_task_git_diff,
            commands::tasks::list_task_runs,
            commands::tasks::list_task_artifacts,
            commands::tasks::read_task_artifact,
            commands::tasks::review_task,
            commands::tasks::archive_task_to_knowledge,
            commands::docs::search_documents,
            commands::docs::distill_meeting_document,
            commands::docs::read_workspace_asset,
            commands::docs::open_workspace_asset,
            commands::docs::save_doc_pasted_asset,
            commands::docs::rename_document,
            commands::docs::update_document_tags,
            commands::docs::list_document_versions,
            commands::docs::read_document_version,
            commands::docs::restore_document_version,
            commands::system::get_scheduler_status,
            commands::system::list_trash,
            commands::system::restore_trash_item,
            commands::system::empty_trash,
            commands::system::open_trash_dir,
            commands::monitor::get_quota_overview,
            commands::monitor::reset_quota,
            commands::monitor::list_quota_logs,
            commands::monitor::adjust_quota_usage,
            commands::monitor::probe_tools,
            commands::monitor::get_traffic_monitor,
            commands::monitor::clear_traffic_logs,
            commands::monitor::get_traffic_gateway_overview,
            commands::monitor::save_traffic_gateway_config,
            commands::monitor::start_traffic_gateway,
            commands::monitor::stop_traffic_gateway,
            commands::monitor::scan_local_cli_configs,
            commands::monitor::clear_gateway_logs,
            commands::system::get_tools_yaml,
            commands::system::save_tools_yaml_text,
            commands::system::update_scheduler_settings,
            commands::system::update_desktop_tool_automation,
            commands::system::save_im_push_config,
            commands::system::test_im_push,
            commands::system::get_workspace_sync_status,
            commands::system::run_workspace_git_sync,
            commands::system::export_workspace_snapshot,
            commands::system::import_workspace_snapshot,
            commands::system::save_quick_capture_config,
            commands::system::toggle_quick_capture,
            commands::system::hide_quick_capture,
            commands::system::focus_main_window,
            commands::system::quick_chat_ask,
            commands::system::quick_chat_abort,
            commands::system::list_quick_chat_sessions,
            commands::system::get_quick_chat_messages,
            commands::system::create_quick_chat_session,
            commands::system::update_quick_chat_session,
            commands::system::delete_quick_chat_session,
            commands::system::get_tunnel_status,
            commands::system::start_cloudflare_tunnel,
            commands::system::stop_cloudflare_tunnel,
            commands::system::revoke_all_external_credentials,
            commands::system::abort_and_rollback_git_sync,
            commands::system::save_updater_config,
            commands::system::check_app_update,
            commands::system::install_app_update,
            commands::docs::ocr_workspace_doc,
            commands::docs::ask_knowledge_base,
            commands::system::set_workspace,
            commands::system::get_autostart_enabled,
            commands::system::set_autostart_enabled,
            commands::system::get_mcp_status,
            commands::system::restart_mcp_server,
            commands::system::get_external_mcp_status,
            commands::system::reload_external_mcp_servers,
            commands::system::mcp_config_snippet,
            commands::system::detect_mcp_clients,
            commands::system::write_mcp_config_file,
            commands::autonomy::list_triggers,
            commands::autonomy::create_trigger,
            commands::autonomy::update_trigger,
            commands::autonomy::delete_trigger,
            commands::autonomy::run_trigger_now,
            commands::autonomy::answer_clarification,
            commands::autonomy::list_playbooks,
            commands::autonomy::save_custom_playbook,
            commands::autonomy::distill_sop_draft,
            commands::autonomy::run_playbook,
            commands::autonomy::get_daily_digest,
            commands::autonomy::get_project_memory,
            commands::autonomy::save_project_memory,
            commands::system::rotate_webhook_token,
            commands::analytics::get_task_board,
            commands::advisor::run_advisor_scan,
            commands::advisor::trigger_ai_reflection,
            commands::advisor::list_insights,
            commands::advisor::resolve_insight,
            commands::advisor::list_memory_items,
            commands::advisor::save_memory_item,
            commands::advisor::confirm_memory_item,
            commands::advisor::delete_memory_item,
            commands::advisor::get_user_profile_memory,
            commands::advisor::save_user_profile_memory,
            commands::advisor::list_reflection_runs,
            commands::advisor::recommend_tool,
            commands::advisor::consolidate_memories,
            commands::advisor::get_cloud_llm_config,
            commands::advisor::save_cloud_llm_config,
            commands::advisor::test_cloud_llm_connection,
            commands::advisor::run_cloud_reflection,
            commands::advisor::get_embedding_status,
            commands::advisor::sync_doc_embeddings,
            commands::advisor::hybrid_search_documents,
            commands::advisor::delete_custom_playbook,
            commands::employees::list_employees,
            commands::employees::create_employee,
            commands::employees::update_employee,
            commands::employees::delete_employee,
            commands::employees::seed_default_employees,
            commands::chat::list_chat_groups,
            commands::chat::create_chat_group,
            commands::chat::update_chat_group,
            commands::chat::delete_chat_group,
            commands::chat::list_chat_messages,
            commands::chat::send_chat_message,
            commands::chat::abort_chat_message,
            commands::chat::cancel_queued_chat_message,
            commands::chat::delete_chat_message,
            commands::chat::edit_chat_message,
            commands::chat::clear_chat_messages,
            commands::chat::get_chat_message_log,
            commands::chat::read_chat_attachment,
            commands::chat::save_chat_to_knowledge,
            commands::chat::save_chat_to_project_memory,
            commands::goals::configure_goal_objective,
            commands::goals::update_goal_objective,
            commands::goals::delete_goal_objective,
            commands::goals::resolve_goal_decision,
            commands::goals::list_goals,
            commands::goals::get_goal_deliveries,
            commands::goals::get_goal_board_detail,
            commands::goals::suggest_goal_plan,
            commands::goals::create_goal,
            commands::goals::update_goal,
            commands::goals::update_goal_state,
            commands::goals::update_goal_planning_phase,
            commands::goals::upsert_goal_milestones,
            commands::goals::delete_goal_milestone,
            commands::goals::approve_goal_plan,
            commands::goals::request_goal_plan_revision,
            commands::goals::update_goal_milestone_baselines,
            commands::goals::compile_goal_final_report,
            commands::goals::complete_goal_verification,
            commands::goals::delete_goal,
            commands::goals::run_goal_heartbeat_now,
            commands::watch_folders::list_watch_folders,
            commands::watch_folders::create_watch_folder,
            commands::watch_folders::update_watch_folder,
            commands::watch_folders::delete_watch_folder,
            commands::watch_folders::scan_watch_folder_now,
            commands::watch_folders::list_watch_folder_records,
            commands::watch_folders::detect_common_watch_dirs,
            commands::facts::list_canonical_facts,
            commands::facts::list_conflict_tickets,
            commands::facts::resolve_conflict_ticket,
            commands::facts::get_review_inbox_summary
        ])
        .build(tauri::generate_context!())
        .expect("构建 WorkSinan 应用失败")
        .run(|_app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                tauri::async_runtime::block_on(mcp::global_external_registry().shutdown_all());
            }
        });
}
