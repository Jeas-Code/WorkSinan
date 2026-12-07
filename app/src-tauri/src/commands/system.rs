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
