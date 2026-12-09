#[cfg(target_os = "macos")]
use std::fs;
use std::path::Path;
use std::time::Duration;

use tauri::State;

use crate::config;
use crate::db::{self, QuotaLog};
use crate::{runner, AppState};

use super::{ToolProbeDto, ToolQuotaDto};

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
pub fn get_quota_overview(state: State<'_, AppState>) -> Result<Vec<ToolQuotaDto>, String> {
    quota_overview(&state)
}

#[tauri::command]
pub fn reset_quota(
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
pub fn list_quota_logs(
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<Vec<QuotaLog>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_quota_logs(&conn, limit.unwrap_or(100).clamp(1, 1000))
}

/// 人工校准额度流水：写入一条 request_count=0、usage_source=manual 的记录
#[tauri::command]
pub fn adjust_quota_usage(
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
pub async fn probe_tools(state: State<'_, AppState>) -> Result<Vec<ToolProbeDto>, String> {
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

/// 采集当前正在运行的所有 AI 工具的实时流量与请求连接日志
#[tauri::command]
pub async fn get_traffic_monitor(
    state: State<'_, AppState>,
) -> Result<crate::traffic_monitor::TrafficOverviewDto, String> {
    let configured_tools = {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?;
        bundle.tools.tools.clone()
    };

    let running_pids: std::collections::HashMap<u32, (String, String)> = {
        let map = state
            .running
            .lock()
            .map_err(|_| "读取运行状态失败".to_string())?;
        map.values()
            .filter(|proc| proc.pid > 0)
            .map(|proc| {
                let name = configured_tools
                    .get(&proc.tool_key)
                    .map(|t| t.name.clone())
                    .unwrap_or_else(|| proc.tool_key.clone());
                (proc.pid, (proc.tool_key.clone(), name))
            })
            .collect()
    };

    crate::traffic_monitor::collect_traffic_overview(
        &configured_tools,
        &running_pids,
        &state.traffic_monitor,
    )
    .await
}

/// 清空内存中保留的历史流量请求日志
#[tauri::command]
pub fn clear_traffic_logs(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state
        .traffic_monitor
        .lock()
        .map_err(|_| "流量监控状态锁不可用".to_string())?;
    guard.clear_logs();
    Ok(())
}

// ------------------------------------------------------------------ 命令：本地流量转发网关 & 原生会话/Web 采集

fn build_gateway_overview(
    state: &AppState,
) -> Result<crate::traffic_gateway::TrafficGatewayOverviewDto, String> {
    let config = state
        .gateway_config
        .read()
        .map_err(|_| "读取网关配置失败".to_string())?
        .clone();
    let status = state
        .gateway_status
        .lock()
        .map_err(|_| "读取网关状态失败".to_string())?
        .clone();
    let detected_routes = crate::traffic_gateway::discover_local_cli_routes(config.port);

    let mut logs = state
        .gateway_runtime
        .lock()
        .map_err(|_| "读取网关日志失败".to_string())?
        .snapshot_logs();

    let (session_sources, session_log_count) = if config.scan_local_sessions {
        let (session_logs, sources) = crate::traffic_gateway::collect_local_session_logs(100);
        let count = session_logs.len();
        logs.extend(session_logs);
        logs.sort_by(|a, b| b.recorded_at.cmp(&a.recorded_at));
        (sources, count)
    } else {
        (Vec::new(), 0)
    };

    let discovery = crate::traffic_gateway::LocalDiscoverySummaryDto {
        detected_routes,
        imported_count: 0,
        session_sources,
        session_log_count,
    };

    let active_models = crate::traffic_gateway::build_active_model_hints(&logs, &config.routes);

    Ok(crate::traffic_gateway::TrafficGatewayOverviewDto {
        status,
        config,
        discovery,
        active_models,
        logs,
    })
}

/// 获取本地流量转发网关状态、配置、本机 CLI 探测摘要与精确模型请求日志
#[tauri::command]
pub fn get_traffic_gateway_overview(
    state: State<'_, AppState>,
) -> Result<crate::traffic_gateway::TrafficGatewayOverviewDto, String> {
    build_gateway_overview(&state)
}

/// 保存本地流量转发网关配置（如果网关正在运行且端口/主机变更，自动热重启）
#[tauri::command]
pub async fn save_traffic_gateway_config(
    state: State<'_, AppState>,
    config: crate::traffic_gateway::GatewayConfig,
) -> Result<crate::traffic_gateway::TrafficGatewayOverviewDto, String> {
    let root = {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取工作区配置失败".to_string())?;
        bundle.workspace_root.clone()
    };
    let clean = crate::traffic_gateway::save_gateway_config(&root, &config)?;
    let need_restart = {
        let prev = state
            .gateway_config
            .read()
            .map_err(|_| "读取网关配置失败".to_string())?;
        let was_running = state
            .gateway_status
            .lock()
            .map(|s| s.running)
            .unwrap_or(false);
        was_running && (prev.host != clean.host || prev.port != clean.port)
    };
    {
        let mut guard = state
            .gateway_config
            .write()
            .map_err(|_| "写入网关配置失败".to_string())?;
        *guard = clean.clone();
    }
    if let Ok(mut st) = state.gateway_status.lock() {
        st.host = clean.host.clone();
        st.port = clean.port;
        st.base_url = format!("http://{}:{}", clean.host, clean.port);
    }
    if need_restart {
        let _ = crate::restart_traffic_gateway(&state).await;
    }
    build_gateway_overview(&state)
}

/// 启动本地 HTTP API 流量转发网关
#[tauri::command]
pub async fn start_traffic_gateway(
    state: State<'_, AppState>,
) -> Result<crate::traffic_gateway::TrafficGatewayOverviewDto, String> {
    let _ = crate::restart_traffic_gateway(&state).await;
    build_gateway_overview(&state)
}

/// 停止本地 HTTP API 流量转发网关
#[tauri::command]
pub async fn stop_traffic_gateway(
    state: State<'_, AppState>,
) -> Result<crate::traffic_gateway::TrafficGatewayOverviewDto, String> {
    crate::stop_traffic_gateway_inner(&state).await;
    build_gateway_overview(&state)
}

/// 一键扫描本机主流 AI CLI 配置文件（~/.claude / ~/.codex / ~/.gemini）只读同步上游路由与默认模型（绝不保存 API Key）
#[tauri::command]
pub fn scan_local_cli_configs(
    state: State<'_, AppState>,
) -> Result<crate::traffic_gateway::TrafficGatewayOverviewDto, String> {
    let root = {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取工作区配置失败".to_string())?;
        bundle.workspace_root.clone()
    };
    let current_port = state
        .gateway_config
        .read()
        .map(|c| c.port)
        .unwrap_or(crate::traffic_gateway::DEFAULT_GATEWAY_PORT);
    let detected = crate::traffic_gateway::discover_local_cli_routes(current_port);
    let imported = {
        let mut guard = state
            .gateway_config
            .write()
            .map_err(|_| "写入网关配置失败".to_string())?;
        let count = crate::traffic_gateway::merge_detected_routes(&mut guard, &detected);
        let saved = crate::traffic_gateway::save_gateway_config(&root, &guard)?;
        *guard = saved;
        count
    };
    let mut overview = build_gateway_overview(&state)?;
    overview.discovery.imported_count = imported;
    Ok(overview)
}

/// 清空 WorkSinan 本地网关与 Web 端采集的内存请求日志
#[tauri::command]
pub fn clear_gateway_logs(
    state: State<'_, AppState>,
) -> Result<crate::traffic_gateway::TrafficGatewayOverviewDto, String> {
    if let Ok(mut rt) = state.gateway_runtime.lock() {
        rt.clear_logs();
    }
    build_gateway_overview(&state)
}
