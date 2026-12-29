use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::mcp::McpStatus;
use crate::runner::EventSink;
use crate::scheduler::SchedulerStatus;
use crate::{config, db, restart_mcp, runner, scheduler, workspace, AppSink, AppState};

use super::{build_bootstrap, legacy_output_fallback, BootstrapDto, McpClientDto, McpSnippetDto};

// ------------------------------------------------------------------ 命令：基础

#[tauri::command]
pub fn get_bootstrap(state: State<'_, AppState>) -> Result<BootstrapDto, String> {
    build_bootstrap(&state)
}

#[tauri::command]
pub fn get_app_appearance(
    state: State<'_, AppState>,
) -> Result<crate::appearance::AppearanceConfig, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    Ok(crate::appearance::load_appearance(&root))
}

#[tauri::command]
pub fn sync_app_appearance(
    state: State<'_, AppState>,
    appearance: crate::appearance::AppearanceConfig,
) -> Result<crate::appearance::AppearanceConfig, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    crate::appearance::save_appearance(&root, &appearance)
}

#[tauri::command]
pub fn open_workspace_dir(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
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
pub fn open_output_dir(app: AppHandle, path: String) -> Result<(), String> {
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

#[tauri::command]
pub fn get_scheduler_status(state: State<'_, AppState>) -> SchedulerStatus {
    state
        .scheduler_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

#[tauri::command]
pub fn list_trash(state: State<'_, AppState>) -> Result<Vec<workspace::TrashItem>, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::list_trash(&root)
}

#[tauri::command]
pub fn restore_trash_item(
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
pub fn empty_trash(state: State<'_, AppState>) -> Result<usize, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::empty_trash(&root)
}

#[tauri::command]
pub fn open_trash_dir(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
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

// ------------------------------------------------------------------ 命令：设置

#[tauri::command]
pub fn get_tools_yaml(state: State<'_, AppState>) -> Result<String, String> {
    let bundle = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?;
    Ok(bundle.raw_yaml.clone())
}

#[tauri::command]
pub async fn save_tools_yaml_text(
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
    let ext_servers = bundle.tools.external_mcp_servers.clone();
    {
        let mut guard = state.config.write().map_err(|_| "配置不可用".to_string())?;
        *guard = bundle;
    }
    if old_host != new_host || old_port != new_port {
        restart_mcp(&app, &state).await?;
    } else {
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let statuses = crate::mcp::global_external_registry()
                .reload_from_config(&ext_servers)
                .await;
            let _ = app_handle.emit("external-mcp-status-changed", statuses);
        });
    }
    build_bootstrap(&state)
}

#[tauri::command]
pub fn update_scheduler_settings(
    state: State<'_, AppState>,
    enabled: bool,
    interval_seconds: u64,
    max_concurrency: usize,
    auto_context_limit: Option<usize>,
    default_timeout_seconds: Option<u64>,
    auto_extract_meeting_todos: Option<bool>,
) -> Result<BootstrapDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let bundle = config::update_scheduler(
        &root,
        enabled,
        interval_seconds,
        max_concurrency,
        auto_context_limit,
        default_timeout_seconds,
        auto_extract_meeting_todos,
    )?;
    {
        let mut guard = state.config.write().map_err(|_| "配置不可用".to_string())?;
        *guard = bundle;
    }
    build_bootstrap(&state)
}

#[tauri::command]
pub fn update_desktop_tool_automation(
    state: State<'_, AppState>,
    tool_key: String,
    auto_paste: bool,
    auto_submit: bool,
    auto_paste_delay_ms: u64,
    mcp_short_prompt: bool,
) -> Result<BootstrapDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let bundle = config::update_desktop_tool_automation(
        &root,
        &tool_key,
        auto_paste,
        auto_submit,
        auto_paste_delay_ms,
        mcp_short_prompt,
    )?;
    {
        let mut guard = state.config.write().map_err(|_| "配置不可用".to_string())?;
        *guard = bundle;
    }
    build_bootstrap(&state)
}

#[tauri::command]
pub async fn set_workspace(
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

    crate::upgrade::confirm_and_backup(&app, &new_root)?;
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
        state.active_imports.clone(),
    )?;
    if let Err(e) = crate::watch_folders::reload_external_watchers(
        app.clone(),
        state.db.clone(),
        state.config.clone(),
        state.ext_watcher.clone(),
    ) {
        crate::logging::append_app_log(
            &new_root,
            &format!("[watch-folders] 切换工作区后重载外部监听器失败: {e}"),
        );
    }
    restart_mcp(&app, &state).await?;
    let _ = app.emit(
        "workspace-changed",
        json!({ "workspaceRoot": new_root.to_string_lossy() }),
    );
    build_bootstrap(&state)
}

// ------------------------------------------------------------------ 命令：启动行为

#[tauri::command]
pub fn get_autostart_enabled(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch()
        .is_enabled()
        .map_err(|e| format!("读取开机自启状态失败: {e}"))
}

#[tauri::command]
pub fn set_autostart_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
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
pub fn get_mcp_status(state: State<'_, AppState>) -> Result<McpStatus, String> {
    Ok(state
        .mcp_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default())
}

#[tauri::command]
pub async fn restart_mcp_server(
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

#[tauri::command]
pub fn get_external_mcp_status() -> Result<Vec<crate::mcp::ExternalMcpServerStatus>, String> {
    Ok(crate::mcp::global_external_registry().statuses())
}

#[tauri::command]
pub async fn reload_external_mcp_servers(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<crate::mcp::ExternalMcpServerStatus>, String> {
    let servers = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .tools
        .external_mcp_servers
        .clone();
    let statuses = crate::mcp::global_external_registry()
        .reload_from_config(&servers)
        .await;
    let _ = app.emit("external-mcp-status-changed", &statuses);
    Ok(statuses)
}

/// 生成新的 Webhook Token（或清空以关闭 Webhook 入口）并持久化到 tools.yaml
#[tauri::command]
pub fn rotate_webhook_token(
    state: State<'_, AppState>,
    clear: Option<bool>,
) -> Result<BootstrapDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let token = if clear.unwrap_or(false) {
        None
    } else {
        Some(format!("wsn_{}", uuid::Uuid::new_v4().simple()))
    };
    let bundle = config::update_webhook_token(&root, token.as_deref())?;
    {
        let mut guard = state.config.write().map_err(|_| "配置不可用".to_string())?;
        *guard = bundle;
    }
    build_bootstrap(&state)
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
pub fn mcp_config_snippet(state: State<'_, AppState>) -> Result<McpSnippetDto, String> {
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
pub fn detect_mcp_clients() -> Vec<McpClientDto> {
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
pub fn write_mcp_config_file(state: State<'_, AppState>, path: String) -> Result<String, String> {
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

// ------------------------------------------------------------------ 命令：外部 IM 推送

#[tauri::command]
pub fn save_im_push_config(
    state: State<'_, AppState>,
    im_push: config::ImPushConfig,
) -> Result<BootstrapDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let bundle = config::update_im_push(&root, &im_push)?;
    {
        let mut guard = state.config.write().map_err(|_| "配置不可用".to_string())?;
        *guard = bundle;
    }
    build_bootstrap(&state)
}

#[tauri::command]
pub async fn test_im_push(
    state: State<'_, AppState>,
    im_push: Option<config::ImPushConfig>,
) -> Result<(), String> {
    let cfg = match im_push {
        Some(c) => c,
        None => state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?
            .tools
            .im_push
            .clone(),
    };
    crate::im_push::send_im_push(
        &cfg,
        "连通性测试",
        "这是一条来自 WorkSinan 司南的测试推送，说明外部 IM 机器人已配置成功。",
    )
    .await
}

// ------------------------------------------------------------------ 命令：双机同步与快照

#[tauri::command]
pub async fn get_workspace_sync_status(
    state: State<'_, AppState>,
) -> Result<crate::workspace_sync::GitSyncStatus, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    tokio::task::spawn_blocking(move || crate::workspace_sync::get_git_sync_status(&root))
        .await
        .map_err(|e| format!("读取同步状态失败: {e}"))
}

#[tauri::command]
pub async fn run_workspace_git_sync(
    app: AppHandle,
    state: State<'_, AppState>,
    remote_url: Option<String>,
    commit_message: Option<String>,
) -> Result<crate::workspace_sync::GitSyncResult, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let root_clone = root.clone();
    let res = tokio::task::spawn_blocking(move || {
        crate::workspace_sync::run_git_sync(
            &root_clone,
            remote_url.as_deref(),
            commit_message.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("执行 Git 同步失败: {e}"))??;

    if res.pulled {
        let db = state.db.clone();
        let root_sync = root.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(conn) = db.lock() {
                let _ = workspace::sync_documents_force(&conn, &root_sync);
            }
        })
        .await;
        let _ = app.emit("documents-changed", json!({ "reason": "git-sync" }));
    }
    Ok(res)
}

#[tauri::command]
pub async fn export_workspace_snapshot(
    state: State<'_, AppState>,
    dest_path: String,
) -> Result<crate::workspace_sync::SnapshotExportResult, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let dest = PathBuf::from(dest_path.trim());
    if dest.as_os_str().is_empty() {
        return Err("导出文件路径不能为空".to_string());
    }
    tokio::task::spawn_blocking(move || {
        crate::workspace_sync::export_workspace_snapshot(&root, &dest)
    })
    .await
    .map_err(|e| format!("导出工作区快照失败: {e}"))?
}

#[tauri::command]
pub async fn import_workspace_snapshot(
    app: AppHandle,
    state: State<'_, AppState>,
    src_path: String,
) -> Result<crate::workspace_sync::SnapshotImportResult, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let src = PathBuf::from(src_path.trim());
    if src.as_os_str().is_empty() {
        return Err("快照文件路径不能为空".to_string());
    }
    let root_imp = root.clone();
    let res = tokio::task::spawn_blocking(move || {
        crate::workspace_sync::import_workspace_snapshot(&root_imp, &src)
    })
    .await
    .map_err(|e| format!("导入工作区快照失败: {e}"))??;

    if let Ok(bundle) = config::load_config(&root) {
        if let Ok(mut guard) = state.config.write() {
            *guard = bundle;
        }
    }
    let db = state.db.clone();
    let root_sync = root.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(conn) = db.lock() {
            let _ = workspace::sync_documents_force(&conn, &root_sync);
        }
    })
    .await;
    let _ = app.emit("documents-changed", json!({ "reason": "snapshot-import" }));
    Ok(res)
}

// ------------------------------------------------------------------ 全局快捷键悬浮快记框

#[tauri::command]
pub fn save_quick_capture_config(
    app: AppHandle,
    state: State<'_, AppState>,
    cfg: config::QuickCaptureConfig,
) -> Result<config::QuickCaptureConfig, String> {
    let mut next = cfg;
    next.shortcut = next.shortcut.trim().to_string();
    if next.shortcut.is_empty() {
        next.shortcut = "CommandOrControl+Shift+Space".to_string();
    }
    next.default_tool = next
        .default_tool
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    // 先校验并应用全局快捷键注册，避免保存无效快捷键
    crate::apply_quick_capture_shortcut(&app, next.enabled, &next.shortcut)?;

    let (root, tools_cfg) = {
        let mut guard = state
            .config
            .write()
            .map_err(|_| "写入配置失败".to_string())?;
        guard.tools.quick_capture = next.clone();
        (guard.workspace_root.clone(), guard.tools.clone())
    };
    config::save_tools_config(&root, &tools_cfg)?;
    if let Ok(reloaded) = config::load_config(&root) {
        if let Ok(mut guard) = state.config.write() {
            *guard = reloaded;
        }
    }
    Ok(next)
}

#[tauri::command]
pub async fn toggle_quick_capture(app: AppHandle) -> Result<bool, String> {
    crate::toggle_quick_capture_window(app).await
}

#[tauri::command]
pub fn hide_quick_capture(app: AppHandle) -> Result<(), String> {
    crate::hide_quick_capture_window(&app)
}

#[tauri::command]
pub fn focus_main_window(
    app: AppHandle,
    tab: Option<String>,
    task_id: Option<String>,
    session_id: Option<String>,
) -> Result<(), String> {
    use tauri::Manager;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    if tab.is_some() || task_id.is_some() || session_id.is_some() {
        let _ = app.emit(
            "navigate-main",
            json!({
                "tab": tab,
                "taskId": task_id,
                "sessionId": session_id
            }),
        );
    }
    Ok(())
}

#[tauri::command]
pub fn quick_chat_ask(
    app: AppHandle,
    state: State<'_, AppState>,
    req: crate::quick_chat::QuickChatRequest,
) -> Result<crate::quick_chat::QuickChatLaunchResult, String> {
    let employee = if let Some(emp_id) = req
        .employee_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::get_employee(&conn, emp_id)?
    } else {
        None
    };
    crate::quick_chat::launch_quick_chat(
        app,
        state.db.clone(),
        state.config.clone(),
        state.running.clone(),
        state.quick_chat_cancels.clone(),
        employee,
        req,
    )
}

#[tauri::command]
pub fn quick_chat_abort(state: State<'_, AppState>, request_id: String) -> bool {
    crate::quick_chat::abort_quick_chat(&state.quick_chat_cancels, &request_id)
}

#[tauri::command]
pub fn list_quick_chat_sessions(
    state: State<'_, AppState>,
    filter: Option<db::QuickChatSessionFilter>,
) -> Result<Vec<db::QuickChatSession>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_quick_chat_sessions(&conn, &filter.unwrap_or_default())
}

#[tauri::command]
pub fn get_quick_chat_messages(
    state: State<'_, AppState>,
    session_id: String,
    limit: Option<i64>,
) -> Result<Vec<db::QuickChatMessage>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_quick_chat_messages(&conn, &session_id, limit.unwrap_or(200))
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn create_quick_chat_session(
    app: AppHandle,
    state: State<'_, AppState>,
    title: Option<String>,
    target_type: Option<String>,
    tool_key: Option<String>,
    employee_id: Option<String>,
    engine_label: Option<String>,
    work_dir: Option<String>,
    enable_workspace_mcp: Option<bool>,
) -> Result<db::QuickChatSession, String> {
    let now = db::now_string();
    let ttype = match target_type.as_deref() {
        Some("employee") => "employee".to_string(),
        _ => "tool".to_string(),
    };
    let label = engine_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("云端大模型")
        .to_string();
    let session = db::QuickChatSession {
        id: uuid::Uuid::new_v4().to_string(),
        title: title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("新对话")
            .to_string(),
        target_type: ttype.clone(),
        tool_key: if ttype == "tool" { tool_key } else { None },
        employee_id: if ttype == "employee" {
            employee_id
        } else {
            None
        },
        engine_label: label,
        work_dir: work_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        enable_workspace_mcp: enable_workspace_mcp.unwrap_or(true),
        message_count: 0,
        last_preview: String::new(),
        created_at: now.clone(),
        updated_at: now,
    };
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::insert_quick_chat_session(&conn, &session)?;
    }
    let _ = app.emit(
        "quick-chat-sessions-changed",
        json!({ "sessionId": session.id }),
    );
    Ok(session)
}

#[tauri::command]
pub fn update_quick_chat_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    patch: db::QuickChatSessionPatch,
) -> Result<Option<db::QuickChatSession>, String> {
    let updated = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::update_quick_chat_session(&conn, &session_id, &patch)?
    };
    if updated.is_some() {
        let _ = app.emit(
            "quick-chat-sessions-changed",
            json!({ "sessionId": session_id }),
        );
    }
    Ok(updated)
}

#[tauri::command]
pub fn delete_quick_chat_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<bool, String> {
    let deleted = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_quick_chat_session(&conn, &session_id)?
    };
    if deleted {
        let _ = app.emit(
            "quick-chat-sessions-changed",
            json!({ "sessionId": session_id, "deleted": true }),
        );
    }
    Ok(deleted)
}

// ------------------------------------------------------------------ 内网穿透（Cloudflare / Tailscale）

#[tauri::command]
pub async fn get_tunnel_status(
    state: State<'_, AppState>,
) -> Result<crate::tunnel::TunnelStatusDto, String> {
    let port = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .tools
        .mcp_server
        .port;
    let runtime = state.tunnel.clone();
    tokio::task::spawn_blocking(move || crate::tunnel::probe_tunnel_status(&runtime, port))
        .await
        .map_err(|e| format!("探测内网穿透工具失败: {e}"))
}

#[tauri::command]
pub async fn start_cloudflare_tunnel(
    state: State<'_, AppState>,
) -> Result<crate::tunnel::TunnelStatusDto, String> {
    let (root, port, has_any_secret) = {
        let guard = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?;
        let im = &guard.tools.im_push;
        let any_secret = im
            .secret
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
            || im
                .feishu_verification_token
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
            || im
                .feishu_encrypt_key
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
            || guard
                .tools
                .mcp_server
                .webhook_token
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty());
        (
            guard.workspace_root.clone(),
            guard.tools.mcp_server.port,
            any_secret,
        )
    };
    if !has_any_secret {
        return Err(
            "安全拦截：请先配置加签密钥 Secret、飞书校验 Token/Encrypt Key 或 Webhook Token 后再开启公网回调隧道"
                .to_string(),
        );
    }
    let runtime = state.tunnel.clone();
    let url =
        tokio::task::spawn_blocking(move || crate::tunnel::start_cloudflare_tunnel(&runtime, port))
            .await
            .map_err(|e| format!("启动临时隧道失败: {e}"))??;

    // 自动回填到 im_push.public_callback_url 并持久化
    let tools_cfg = {
        let mut guard = state
            .config
            .write()
            .map_err(|_| "写入配置失败".to_string())?;
        guard.tools.im_push.public_callback_url = Some(url);
        guard.tools.clone()
    };
    config::save_tools_config(&root, &tools_cfg)?;
    if let Ok(reloaded) = config::load_config(&root) {
        if let Ok(mut guard) = state.config.write() {
            *guard = reloaded;
        }
    }

    let runtime2 = state.tunnel.clone();
    tokio::task::spawn_blocking(move || crate::tunnel::probe_tunnel_status(&runtime2, port))
        .await
        .map_err(|e| format!("刷新隧道状态失败: {e}"))
}

#[tauri::command]
pub async fn stop_cloudflare_tunnel(
    state: State<'_, AppState>,
) -> Result<crate::tunnel::TunnelStatusDto, String> {
    let port = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .tools
        .mcp_server
        .port;
    let runtime = state.tunnel.clone();
    tokio::task::spawn_blocking(move || {
        crate::tunnel::stop_cloudflare_tunnel(&runtime);
        crate::tunnel::probe_tunnel_status(&runtime, port)
    })
    .await
    .map_err(|e| format!("停止隧道失败: {e}"))
}

/// 一键撤销全部外部回调凭据并停止公网隧道
#[tauri::command]
pub async fn revoke_all_external_credentials(
    state: State<'_, AppState>,
) -> Result<BootstrapDto, String> {
    let runtime = state.tunnel.clone();
    let _ =
        tokio::task::spawn_blocking(move || crate::tunnel::stop_cloudflare_tunnel(&runtime)).await;

    let (root, tools_cfg) = {
        let mut guard = state
            .config
            .write()
            .map_err(|_| "写入配置失败".to_string())?;
        guard.tools.mcp_server.webhook_token = None;
        guard.tools.im_push.enabled = false;
        guard.tools.im_push.secret = None;
        guard.tools.im_push.public_callback_url = None;
        guard.tools.im_push.feishu_verification_token = None;
        guard.tools.im_push.feishu_encrypt_key = None;
        (guard.workspace_root.clone(), guard.tools.clone())
    };
    config::save_tools_config(&root, &tools_cfg)?;
    let path = root.join("config").join("tools.yaml");
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(mut value) = serde_yaml::from_str::<serde_yaml::Value>(&raw) {
            if let serde_yaml::Value::Mapping(root_map) = &mut value {
                if let Some(serde_yaml::Value::Mapping(mcp)) =
                    root_map.get_mut(serde_yaml::Value::String("mcp_server".into()))
                {
                    mcp.remove(serde_yaml::Value::String("webhook_token".into()));
                }
            }
            if let Ok(text) = serde_yaml::to_string(&value) {
                let _ = fs::write(&path, text);
            }
        }
    }
    if let Ok(reloaded) = config::load_config(&root) {
        if let Ok(mut guard) = state.config.write() {
            *guard = reloaded;
        }
    }
    build_bootstrap(&state)
}

/// 中止冲突中的 Git 同步并回退到同步前恢复点
#[tauri::command]
pub async fn abort_and_rollback_git_sync(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<crate::workspace_sync::GitSyncStatus, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let root_for_task = root.clone();
    let status = tokio::task::spawn_blocking(move || {
        crate::workspace_sync::abort_and_rollback_git_sync(&root_for_task)
    })
    .await
    .map_err(|e| format!("回退 Git 同步失败: {e}"))??;
    let db = state.db.clone();
    let root_sync = root.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(conn) = db.lock() {
            let _ = workspace::sync_documents_force(&conn, &root_sync);
        }
    })
    .await;
    let _ = app.emit("documents-changed", json!({ "reason": "git-rollback" }));
    Ok(status)
}

// ------------------------------------------------------------------ 应用自动更新（tauri-plugin-updater）

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateCheckDto {
    pub configured: bool,
    pub available: bool,
    pub current_version: String,
    pub version: Option<String>,
    pub pub_date: Option<String>,
    pub notes: Option<String>,
    pub endpoint: Option<String>,
    pub message: String,
}

fn resolve_updater_settings(
    state: &State<'_, AppState>,
) -> Result<(Option<String>, Option<String>), String> {
    let cfg = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .tools
        .updater
        .clone();
    let endpoint = cfg
        .endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            std::env::var("WORKSINAN_UPDATER_ENDPOINT")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    let pubkey = cfg
        .pubkey
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            std::env::var("WORKSINAN_UPDATER_PUBKEY")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    Ok((endpoint, pubkey))
}

#[tauri::command]
pub fn save_updater_config(
    state: State<'_, AppState>,
    cfg: config::UpdaterConfig,
) -> Result<config::UpdaterConfig, String> {
    let next = config::UpdaterConfig {
        endpoint: cfg
            .endpoint
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        pubkey: cfg
            .pubkey
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        auto_check: cfg.auto_check,
    };
    let (root, tools_cfg) = {
        let mut guard = state
            .config
            .write()
            .map_err(|_| "写入配置失败".to_string())?;
        guard.tools.updater = next.clone();
        (guard.workspace_root.clone(), guard.tools.clone())
    };
    config::save_tools_config(&root, &tools_cfg)?;
    if let Ok(reloaded) = config::load_config(&root) {
        if let Ok(mut guard) = state.config.write() {
            *guard = reloaded;
        }
    }
    Ok(next)
}

#[tauri::command]
pub async fn check_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppUpdateCheckDto, String> {
    use tauri_plugin_updater::UpdaterExt;

    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let (endpoint_opt, pubkey_opt) = resolve_updater_settings(&state)?;

    let (Some(endpoint), Some(pubkey)) = (endpoint_opt.clone(), pubkey_opt) else {
        return Ok(AppUpdateCheckDto {
            configured: false,
            available: false,
            current_version,
            version: None,
            pub_date: None,
            notes: None,
            endpoint: endpoint_opt,
            message: "尚未配置更新源 URL 与签名公钥；配置后即可一键在线检查与升级。".to_string(),
        });
    };

    let url = tauri::Url::parse(&endpoint).map_err(|e| format!("更新源 URL 格式无效: {e}"))?;
    let updater = app
        .updater_builder()
        .endpoints(vec![url])
        .map_err(|e| format!("配置更新源失败: {e}"))?
        .pubkey(pubkey)
        .build()
        .map_err(|e| format!("初始化自动更新器失败: {e}"))?;

    match updater
        .check()
        .await
        .map_err(|e| format!("检查更新失败: {e}"))?
    {
        Some(update) => Ok(AppUpdateCheckDto {
            configured: true,
            available: true,
            current_version,
            version: Some(update.version.clone()),
            pub_date: update.date.map(|d| d.to_string()),
            notes: update.body.clone(),
            endpoint: Some(endpoint),
            message: format!("发现新版本 v{}，可立即下载并重启安装", update.version),
        }),
        None => Ok(AppUpdateCheckDto {
            configured: true,
            available: false,
            current_version: current_version.clone(),
            version: None,
            pub_date: None,
            notes: None,
            endpoint: Some(endpoint),
            message: format!("当前 v{current_version} 已是最新版本"),
        }),
    }
}

#[tauri::command]
pub async fn install_app_update(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;

    let (endpoint_opt, pubkey_opt) = resolve_updater_settings(&state)?;
    let (Some(endpoint), Some(pubkey)) = (endpoint_opt, pubkey_opt) else {
        return Err("尚未配置更新源 URL 与签名公钥，无法执行自动更新".to_string());
    };
    let url = tauri::Url::parse(&endpoint).map_err(|e| format!("更新源 URL 格式无效: {e}"))?;
    let updater = app
        .updater_builder()
        .endpoints(vec![url])
        .map_err(|e| format!("配置更新源失败: {e}"))?
        .pubkey(pubkey)
        .build()
        .map_err(|e| format!("初始化自动更新器失败: {e}"))?;

    let Some(update) = updater
        .check()
        .await
        .map_err(|e| format!("检查更新失败: {e}"))?
    else {
        return Err("当前已是最新版本，无需更新".to_string());
    };

    let app_for_progress = app.clone();
    let app_for_finish = app.clone();
    let downloaded = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let downloaded_cb = downloaded.clone();

    update
        .download_and_install(
            move |chunk_len, content_len| {
                let total = downloaded_cb
                    .fetch_add(chunk_len as u64, std::sync::atomic::Ordering::Relaxed)
                    + chunk_len as u64;
                let _ = app_for_progress.emit(
                    "app-update-progress",
                    json!({
                        "stage": "downloading",
                        "downloaded": total,
                        "total": content_len
                    }),
                );
            },
            move || {
                let _ = app_for_finish.emit(
                    "app-update-progress",
                    json!({
                        "stage": "installing"
                    }),
                );
            },
        )
        .await
        .map_err(|e| format!("下载或安装更新失败: {e}"))?;

    app.restart();
}
