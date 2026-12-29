pub mod advisor;
pub mod analytics;
pub mod autonomy;
pub mod chat;
pub mod delivery_export;
pub mod docs;
pub mod employees;
pub mod facts;
pub mod goals;
pub mod monitor;
pub mod recovery;
pub mod system;
pub mod tasks;
pub mod team_report;
pub mod watch_folders;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config;
use crate::db::Task;
use crate::mcp::McpStatus;
use crate::AppState;

// ------------------------------------------------------------------ DTO

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchedulerDto {
    pub enabled: bool,
    pub interval_seconds: u64,
    pub max_concurrency: usize,
    pub auto_context_limit: usize,
    pub default_timeout_seconds: u64,
    pub auto_extract_meeting_todos: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConfigDto {
    pub host: String,
    pub port: u16,
    pub webhook_token: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfoDto {
    pub key: String,
    pub name: String,
    pub mode: String,
    pub executable: String,
    pub context_file: String,
    pub mcp_enabled: bool,
    pub auto_paste: bool,
    pub auto_submit: bool,
    pub auto_paste_delay_ms: u64,
    pub mcp_short_prompt: bool,
    pub quota_type: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapDto {
    pub workspace_root: String,
    pub outputs_root: String,
    pub tools_yaml: String,
    pub scheduler: SchedulerDto,
    pub mcp: McpConfigDto,
    pub im_push: config::ImPushConfig,
    pub quick_capture: config::QuickCaptureConfig,
    pub updater: config::UpdaterConfig,
    pub tools: Vec<ToolInfoDto>,
    pub mcp_status: McpStatus,
    pub app_version: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolQuotaDto {
    pub key: String,
    pub name: String,
    pub mode: String,
    pub quota_type: Option<String>,
    pub level: String,
    pub ratio: f64,
    pub message: String,
    pub calls_5h: i64,
    pub calls_today: i64,
    pub calls_month: i64,
    pub input_tokens_month: i64,
    pub output_tokens_month: i64,
    pub cost_month: f64,
    pub unknown_logs_month: i64,
    pub warn_threshold: f64,
    pub usage_aggregate: String,
    pub last_log_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolProbeDto {
    pub key: String,
    pub name: String,
    pub mode: String,
    pub executable: String,
    pub found: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    /// 实际唤起方式：app（应用包）/ cli（命令行）/ path（文件路径）
    pub launcher: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpClientDto {
    pub key: String,
    pub name: String,
    pub path: String,
    pub exists: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpSnippetDto {
    pub url: String,
    pub json: String,
    pub cli: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTaskDto {
    pub scheduled_at: Option<String>,
    pub todo_line: Option<usize>,
    pub project_id: Option<String>,
    pub autonomy_mode: Option<String>,
    pub weak_depends_on: Option<Vec<String>>,
    pub revision: Option<i64>,
    pub title: String,
    pub description: Option<String>,
    pub context_doc_ids: Option<Vec<String>>,
    pub assigned_tool: Option<String>,
    pub auto_run: Option<bool>,
    pub tags: Option<Vec<String>>,
    pub work_dir: Option<String>,
    pub priority: Option<i64>,
    pub depends_on: Option<Vec<String>>,
    pub verify_cmd: Option<String>,
    pub auto_approve: Option<bool>,
    pub max_retries: Option<i64>,
    pub max_reworks: Option<i64>,
    pub employee_id: Option<String>,
}

// ------------------------------------------------------------------ 辅助

pub(crate) fn build_bootstrap(state: &AppState) -> Result<BootstrapDto, String> {
    let bundle = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?;
    let mut tools = Vec::new();
    let cloud_cfg = crate::cloud_llm::load_config(&bundle.workspace_root);
    if cloud_cfg.is_chat_ready() {
        tools.push(ToolInfoDto {
            key: config::CLOUD_LLM_TOOL_KEY.to_string(),
            name: format!("云端大模型 ({})", cloud_cfg.model),
            mode: "cloud".to_string(),
            executable: cloud_cfg.model.clone(),
            context_file: "AGENTS.md".to_string(),
            mcp_enabled: false,
            auto_paste: false,
            auto_submit: false,
            auto_paste_delay_ms: config::DEFAULT_AUTO_PASTE_DELAY_MS,
            mcp_short_prompt: false,
            quota_type: None,
        });
    }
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
                auto_paste: tool.auto_paste,
                auto_submit: tool.auto_submit,
                auto_paste_delay_ms: tool
                    .auto_paste_delay_ms
                    .unwrap_or(config::DEFAULT_AUTO_PASTE_DELAY_MS),
                mcp_short_prompt: tool.mcp_short_prompt,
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
            auto_context_limit: bundle.tools.scheduler.auto_context_limit,
            default_timeout_seconds: bundle.tools.scheduler.default_timeout_seconds,
            auto_extract_meeting_todos: bundle.tools.scheduler.auto_extract_meeting_todos,
        },
        mcp: McpConfigDto {
            host: config::sanitize_mcp_host(&bundle.tools.mcp_server.host),
            port: bundle.tools.mcp_server.port,
            webhook_token: bundle.tools.mcp_server.webhook_token.clone(),
        },
        im_push: bundle.tools.im_push.clone(),
        quick_capture: bundle.tools.quick_capture.clone(),
        updater: bundle.tools.updater.clone(),
        tools,
        mcp_status,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

pub(crate) fn legacy_output_fallback(path: &Path) -> PathBuf {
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
pub(crate) fn resolve_task_output(mut task: Task) -> Task {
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

pub(crate) fn task_root(state: &AppState) -> Result<PathBuf, String> {
    Ok(state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone())
}
