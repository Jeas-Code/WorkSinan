use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, RwLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime};

use axum::body::Body;
use axum::extract::{Path as AxumPath, Request, State as AxumState};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Local, TimeZone};
use futures_core::Stream;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};

/// 默认本地网关端口（避开 MCP 默认端口 18765）
pub const DEFAULT_GATEWAY_PORT: u16 = 18766;
/// 内存中保留的网关与 Web 端实时请求日志上限
const MAX_GATEWAY_LOGS: usize = 300;
/// 单个请求体解析模型信息的读取上限（32MB）
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
/// 非流式 JSON 响应解析 usage 的最大缓存字节数（2MB）
const MAX_JSON_INSPECT_BYTES: usize = 2 * 1024 * 1024;
/// 本地会话扫描最多读取的最近文件数
const MAX_SESSION_FILES_PER_TOOL: usize = 12;

/// 允许上报 Web 端 AI 请求元数据的白名单 Origin
const ALLOWED_WEB_INGEST_ORIGINS: &[&str] = &[
    "https://gemini.google.com",
    "https://aistudio.google.com",
    "https://chatgpt.com",
    "https://chat.openai.com",
    "https://claude.ai",
    "https://chat.deepseek.com",
    "https://www.perplexity.ai",
    "https://perplexity.ai",
    "https://grok.com",
    "https://kimi.moonshot.cn",
    "https://kimi.com",
    "https://yuanbao.tencent.com",
    "https://www.doubao.com",
];

// ------------------------------------------------------------------ 配置与 DTO

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GatewayRoute {
    pub app_key: String,
    pub app_name: String,
    pub upstream_url: String,
    pub provider_name: String,
    #[serde(default)]
    pub default_model: Option<String>,
    /// default | cli_config | manual
    #[serde(default = "default_route_source")]
    pub source: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub env_var_hint: String,
}

fn default_route_source() -> String {
    "default".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayConfig {
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default = "default_gateway_host")]
    pub host: String,
    #[serde(default = "default_gateway_port")]
    pub port: u16,
    /// 是否自动只读采集本机 Codex / Claude Code / Gemini CLI 原生会话日志
    #[serde(default = "default_true")]
    pub scan_local_sessions: bool,
    #[serde(default = "default_gateway_routes")]
    pub routes: Vec<GatewayRoute>,
}

fn default_gateway_host() -> String {
    "127.0.0.1".to_string()
}

fn default_gateway_port() -> u16 {
    DEFAULT_GATEWAY_PORT
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            auto_start: false,
            host: default_gateway_host(),
            port: default_gateway_port(),
            scan_local_sessions: true,
            routes: default_gateway_routes(),
        }
    }
}

pub fn default_gateway_routes() -> Vec<GatewayRoute> {
    vec![
        GatewayRoute {
            app_key: "claude".to_string(),
            app_name: "Claude Code".to_string(),
            upstream_url: "https://api.anthropic.com".to_string(),
            provider_name: "Anthropic 官方".to_string(),
            default_model: None,
            source: "default".to_string(),
            enabled: true,
            env_var_hint: "ANTHROPIC_BASE_URL".to_string(),
        },
        GatewayRoute {
            app_key: "codex".to_string(),
            app_name: "Codex".to_string(),
            upstream_url: "https://api.openai.com".to_string(),
            provider_name: "OpenAI 官方".to_string(),
            default_model: None,
            source: "default".to_string(),
            enabled: true,
            env_var_hint: "OPENAI_BASE_URL".to_string(),
        },
        GatewayRoute {
            app_key: "gemini".to_string(),
            app_name: "Gemini CLI".to_string(),
            upstream_url: "https://generativelanguage.googleapis.com".to_string(),
            provider_name: "Google Gemini".to_string(),
            default_model: None,
            source: "default".to_string(),
            enabled: true,
            env_var_hint: "GOOGLE_GEMINI_BASE_URL".to_string(),
        },
        GatewayRoute {
            app_key: "opencode".to_string(),
            app_name: "OpenCode".to_string(),
            upstream_url: "https://api.openai.com".to_string(),
            provider_name: "OpenAI 兼容".to_string(),
            default_model: None,
            source: "default".to_string(),
            enabled: true,
            env_var_hint: "OPENAI_BASE_URL".to_string(),
        },
        GatewayRoute {
            app_key: "deepseek".to_string(),
            app_name: "DeepSeek".to_string(),
            upstream_url: "https://api.deepseek.com".to_string(),
            provider_name: "DeepSeek 官方".to_string(),
            default_model: None,
            source: "default".to_string(),
            enabled: true,
            env_var_hint: "OPENAI_BASE_URL".to_string(),
        },
    ]
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GatewayStatusDto {
    pub running: bool,
    pub host: String,
    pub port: u16,
    pub base_url: String,
    pub error: Option<String>,
    pub started_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayRequestLogDto {
    pub id: String,
    pub recorded_at: String,
    /// gateway（本地转发网关）| session_log（本机原生会话采集）| web_ingest（浏览器 Web 端采集）
    pub source: String,
    /// cli | desktop | web
    pub client_type: String,
    pub app_key: String,
    pub app_name: String,
    pub provider_name: String,
    pub model: String,
    pub method: String,
    pub request_path: String,
    pub upstream_host: String,
    pub upstream_url: String,
    pub client_ip: String,
    /// proxy | tun_proxy | direct | local
    pub route_type: String,
    pub route_detail: String,
    pub status_code: u16,
    pub stream: bool,
    pub request_bytes: u64,
    pub response_bytes: u64,
    pub total_bytes: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cost_usd: Option<f64>,
    pub ttft_ms: Option<u64>,
    pub duration_ms: u64,
    pub tokens_per_sec: Option<f64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LocalCliDetectedRouteDto {
    pub app_key: String,
    pub app_name: String,
    pub provider_name: String,
    pub upstream_url: String,
    pub default_model: Option<String>,
    pub source_file: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LocalDiscoverySummaryDto {
    pub detected_routes: Vec<LocalCliDetectedRouteDto>,
    pub imported_count: usize,
    pub session_sources: Vec<String>,
    pub session_log_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveModelHintDto {
    pub app_key: String,
    pub app_name: String,
    pub client_type: String,
    pub model: String,
    pub provider_name: String,
    pub source: String,
    pub last_seen_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficGatewayOverviewDto {
    pub status: GatewayStatusDto,
    pub config: GatewayConfig,
    pub discovery: LocalDiscoverySummaryDto,
    pub active_models: Vec<ActiveModelHintDto>,
    pub logs: Vec<GatewayRequestLogDto>,
}

/// 浏览器 Web 端（如 Gemini Web / AI Studio / ChatGPT Web / Claude Web）上报的请求元数据
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebIngestPayload {
    #[serde(default)]
    pub app_key: Option<String>,
    #[serde(default)]
    pub app_name: Option<String>,
    #[serde(default)]
    pub site_host: Option<String>,
    #[serde(default)]
    pub request_url: Option<String>,
    #[serde(default)]
    pub request_path: Option<String>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub status_code: Option<u16>,
    #[serde(default)]
    pub stream: Option<bool>,
    #[serde(default)]
    pub request_bytes: Option<u64>,
    #[serde(default)]
    pub response_bytes: Option<u64>,
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    #[serde(default)]
    pub cache_read_tokens: Option<u64>,
    #[serde(default)]
    pub ttft_ms: Option<u64>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
}

// ------------------------------------------------------------------ 内存运行态

#[derive(Default)]
pub struct GatewayRuntimeState {
    logs: VecDeque<GatewayRequestLogDto>,
}

impl GatewayRuntimeState {
    pub fn push_log(&mut self, entry: GatewayRequestLogDto) {
        self.logs.push_front(entry);
        while self.logs.len() > MAX_GATEWAY_LOGS {
            self.logs.pop_back();
        }
    }

    pub fn snapshot_logs(&self) -> Vec<GatewayRequestLogDto> {
        self.logs.iter().cloned().collect()
    }

    pub fn clear_logs(&mut self) {
        self.logs.clear();
    }
}

pub struct GatewayShared {
    pub config: Arc<RwLock<GatewayConfig>>,
    pub runtime: Arc<Mutex<GatewayRuntimeState>>,
    pub client: reqwest::Client,
}

impl GatewayShared {
    pub fn new(
        config: Arc<RwLock<GatewayConfig>>,
        runtime: Arc<Mutex<GatewayRuntimeState>>,
    ) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            config,
            runtime,
            client,
        }
    }
}

// ------------------------------------------------------------------ 配置持久化

pub fn sanitize_gateway_host(host: &str) -> String {
    let trimmed = host.trim();
    if trimmed == "127.0.0.1" || trimmed == "::1" || trimmed.eq_ignore_ascii_case("localhost") {
        trimmed.to_string()
    } else {
        "127.0.0.1".to_string()
    }
}

pub fn sanitize_gateway_config(mut cfg: GatewayConfig) -> GatewayConfig {
    cfg.host = sanitize_gateway_host(&cfg.host);
    if cfg.port < 1024 {
        cfg.port = DEFAULT_GATEWAY_PORT;
    }
    if cfg.routes.is_empty() {
        cfg.routes = default_gateway_routes();
    } else {
        for route in &mut cfg.routes {
            route.app_key = normalize_app_key(&route.app_key);
            route.upstream_url = sanitize_upstream_url(&route.upstream_url);
            if route.source != "default" && route.source != "cli_config" && route.source != "manual"
            {
                route.source = "manual".to_string();
            }
            if route.app_name.trim().is_empty() {
                route.app_name = display_name_for_app(&route.app_key);
            }
            if route.env_var_hint.trim().is_empty() {
                route.env_var_hint = env_var_hint_for_app(&route.app_key).to_string();
            }
        }
    }
    cfg
}

pub fn config_file_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join("config").join("traffic_gateway.json")
}

pub fn load_gateway_config(workspace_root: &Path) -> GatewayConfig {
    let path = config_file_path(workspace_root);
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(parsed) = serde_json::from_str::<GatewayConfig>(&text) {
            return sanitize_gateway_config(parsed);
        }
    }
    GatewayConfig::default()
}

pub fn save_gateway_config(
    workspace_root: &Path,
    cfg: &GatewayConfig,
) -> Result<GatewayConfig, String> {
    let clean = sanitize_gateway_config(cfg.clone());
    let path = config_file_path(workspace_root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    let text =
        serde_json::to_string_pretty(&clean).map_err(|e| format!("序列化网关配置失败: {e}"))?;
    std::fs::write(&path, text).map_err(|e| format!("写入网关配置失败: {e}"))?;
    Ok(clean)
}

pub fn normalize_app_key(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower == "gemini_web" || lower.contains("gemini.google") || lower.contains("aistudio") {
        "gemini_web".to_string()
    } else if lower == "chatgpt_web" || lower.contains("chatgpt.com") {
        "chatgpt_web".to_string()
    } else if lower == "claude_web" || lower.contains("claude.ai") {
        "claude_web".to_string()
    } else if lower == "deepseek_web" || lower.contains("chat.deepseek") {
        "deepseek_web".to_string()
    } else if lower.contains("claude") {
        "claude".to_string()
    } else if lower.contains("codex") || lower == "openai" {
        "codex".to_string()
    } else if lower.contains("gemini") {
        "gemini".to_string()
    } else if lower.contains("opencode") {
        "opencode".to_string()
    } else if lower.contains("deepseek") {
        "deepseek".to_string()
    } else if lower.contains("kimi") {
        "kimi".to_string()
    } else if lower.contains("minimax") {
        "minimax".to_string()
    } else if lower.contains("grok") {
        "grok".to_string()
    } else if lower.contains("antigravity") || lower == "agy" {
        "antigravity".to_string()
    } else if lower.contains("copilot") {
        "copilot".to_string()
    } else if lower.contains("perplexity") {
        "perplexity_web".to_string()
    } else if lower.is_empty() {
        "custom".to_string()
    } else {
        lower
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }
}

pub fn display_name_for_app(app_key: &str) -> String {
    match app_key {
        "claude" => "Claude Code".to_string(),
        "codex" => "Codex".to_string(),
        "gemini" => "Gemini CLI".to_string(),
        "gemini_web" => "Gemini (Web)".to_string(),
        "chatgpt_web" => "ChatGPT (Web)".to_string(),
        "claude_web" => "Claude (Web)".to_string(),
        "deepseek_web" => "DeepSeek (Web)".to_string(),
        "perplexity_web" => "Perplexity (Web)".to_string(),
        "opencode" => "OpenCode".to_string(),
        "deepseek" => "DeepSeek".to_string(),
        "kimi" => "Kimi".to_string(),
        "minimax" => "MiniMax".to_string(),
        "grok" => "Grok".to_string(),
        "antigravity" => "Antigravity".to_string(),
        "copilot" => "Copilot CLI".to_string(),
        other => other.to_string(),
    }
}

pub fn env_var_hint_for_app(app_key: &str) -> &'static str {
    match app_key {
        "claude" => "ANTHROPIC_BASE_URL",
        "gemini" => "GOOGLE_GEMINI_BASE_URL",
        _ => "OPENAI_BASE_URL",
    }
}

fn sanitize_upstream_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.is_empty() {
        "https://api.openai.com".to_string()
    } else {
        format!("https://{trimmed}")
    }
}

// ------------------------------------------------------------------ 本机 CLI 配置探测与原生会话采集（完全独立，不依赖第三方工具）

pub fn discover_local_cli_routes(gateway_port: u16) -> Vec<LocalCliDetectedRouteDto> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    discover_local_cli_routes_in_home(&home, gateway_port)
}

pub fn discover_local_cli_routes_in_home(
    home: &Path,
    gateway_port: u16,
) -> Vec<LocalCliDetectedRouteDto> {
    let mut routes = Vec::new();
    let self_marker = format!(":{gateway_port}");

    // 1. ~/.claude/settings.json
    let claude_path = home.join(".claude").join("settings.json");
    if let Ok(text) = std::fs::read_to_string(&claude_path) {
        if let Ok(val) = serde_json::from_str::<Value>(&text) {
            let url = extract_base_url_from_json(&val)
                .unwrap_or_else(|| "https://api.anthropic.com".to_string());
            let model = extract_model_from_json(&val);
            if !is_self_loop_url(&url, &self_marker)
                && (url != "https://api.anthropic.com" || model.is_some())
            {
                routes.push(LocalCliDetectedRouteDto {
                    app_key: "claude".to_string(),
                    app_name: "Claude Code".to_string(),
                    provider_name: "Claude 本地配置".to_string(),
                    upstream_url: sanitize_upstream_url(&url),
                    default_model: model,
                    source_file: claude_path.to_string_lossy().to_string(),
                });
            }
        }
    }

    // 2. ~/.codex/config.toml
    let codex_path = home.join(".codex").join("config.toml");
    if let Ok(text) = std::fs::read_to_string(&codex_path) {
        let model = parse_toml_string_field(&text, "model");
        let base_url = parse_toml_string_field(&text, "base_url")
            .unwrap_or_else(|| "https://api.openai.com".to_string());
        let provider = parse_toml_string_field(&text, "model_provider")
            .unwrap_or_else(|| "Codex 本地配置".to_string());
        if !is_self_loop_url(&base_url, &self_marker)
            && (model.is_some() || base_url != "https://api.openai.com")
        {
            routes.push(LocalCliDetectedRouteDto {
                app_key: "codex".to_string(),
                app_name: "Codex".to_string(),
                provider_name: provider,
                upstream_url: sanitize_upstream_url(&base_url),
                default_model: model,
                source_file: codex_path.to_string_lossy().to_string(),
            });
        }
    }

    // 3. ~/.gemini/.env
    let gemini_env = home.join(".gemini").join(".env");
    if let Ok(text) = std::fs::read_to_string(&gemini_env) {
        let base_url = parse_dotenv_field(&text, "GOOGLE_GEMINI_BASE_URL")
            .unwrap_or_else(|| "https://generativelanguage.googleapis.com".to_string());
        let model = parse_dotenv_field(&text, "GEMINI_MODEL");
        if !is_self_loop_url(&base_url, &self_marker)
            && (model.is_some() || base_url != "https://generativelanguage.googleapis.com")
        {
            routes.push(LocalCliDetectedRouteDto {
                app_key: "gemini".to_string(),
                app_name: "Gemini CLI".to_string(),
                provider_name: "Gemini 本地配置".to_string(),
                upstream_url: sanitize_upstream_url(&base_url),
                default_model: model,
                source_file: gemini_env.to_string_lossy().to_string(),
            });
        }
    }

    routes
}

fn is_self_loop_url(url: &str, port_marker: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.contains("127.0.0.1") || lower.contains("localhost")) && lower.contains(port_marker)
}

/// 将本机探测到的 CLI 配置合并到网关路由表（绝不读取或保存 API Key）
pub fn merge_detected_routes(
    cfg: &mut GatewayConfig,
    detected: &[LocalCliDetectedRouteDto],
) -> usize {
    let mut imported = 0usize;
    for item in detected {
        if let Some(existing) = cfg.routes.iter_mut().find(|r| r.app_key == item.app_key) {
            existing.upstream_url = sanitize_upstream_url(&item.upstream_url);
            if !item.provider_name.trim().is_empty() {
                existing.provider_name = item.provider_name.clone();
            }
            if item.default_model.is_some() {
                existing.default_model = item.default_model.clone();
            }
            existing.source = "cli_config".to_string();
            imported += 1;
        } else {
            cfg.routes.push(GatewayRoute {
                app_key: item.app_key.clone(),
                app_name: item.app_name.clone(),
                upstream_url: sanitize_upstream_url(&item.upstream_url),
                provider_name: item.provider_name.clone(),
                default_model: item.default_model.clone(),
                source: "cli_config".to_string(),
                enabled: true,
                env_var_hint: env_var_hint_for_app(&item.app_key).to_string(),
            });
            imported += 1;
        }
    }
    imported
}

/// WorkSinan 原生采集本机 Codex / Claude Code / Gemini CLI 会话日志中的模型与 Token 记录（严格只读）
pub fn collect_local_session_logs(limit: usize) -> (Vec<GatewayRequestLogDto>, Vec<String>) {
    let Some(home) = dirs::home_dir() else {
        return (Vec::new(), Vec::new());
    };
    collect_local_session_logs_in_home(&home, limit)
}

pub fn collect_local_session_logs_in_home(
    home: &Path,
    limit: usize,
) -> (Vec<GatewayRequestLogDto>, Vec<String>) {
    let mut logs: Vec<GatewayRequestLogDto> = Vec::new();
    let mut sources: Vec<String> = Vec::new();

    let codex_dir = home.join(".codex").join("sessions");
    if codex_dir.is_dir() {
        let parsed = scan_codex_sessions(&codex_dir);
        if !parsed.is_empty() {
            sources.push("Codex 本地会话".to_string());
            logs.extend(parsed);
        }
    }

    let claude_dir = home.join(".claude").join("projects");
    if claude_dir.is_dir() {
        let parsed = scan_claude_sessions(&claude_dir);
        if !parsed.is_empty() {
            sources.push("Claude Code 本地会话".to_string());
            logs.extend(parsed);
        }
    }

    let gemini_dir = home.join(".gemini");
    if gemini_dir.is_dir() {
        let parsed = scan_gemini_sessions(&gemini_dir);
        if !parsed.is_empty() {
            sources.push("Gemini CLI 本地会话".to_string());
            logs.extend(parsed);
        }
    }

    logs.sort_by(|a, b| b.recorded_at.cmp(&a.recorded_at));
    logs.truncate(limit.clamp(1, 200));
    (logs, sources)
}

fn collect_recent_files_by_ext(
    root: &Path,
    ext: &str,
    max_depth: usize,
    max_files: usize,
) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    walk_files_recursive(root, ext, max_depth, &mut found);
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    found.into_iter().take(max_files).map(|(_, p)| p).collect()
}

fn walk_files_recursive(
    dir: &Path,
    ext: &str,
    depth_left: usize,
    out: &mut Vec<(SystemTime, PathBuf)>,
) {
    if depth_left == 0 || out.len() >= 2000 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_files_recursive(&path, ext, depth_left - 1, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case(ext))
            .unwrap_or(false)
        {
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((mtime, path));
        }
    }
}

fn scan_codex_sessions(codex_sessions_dir: &Path) -> Vec<GatewayRequestLogDto> {
    let files =
        collect_recent_files_by_ext(codex_sessions_dir, "jsonl", 5, MAX_SESSION_FILES_PER_TOOL);
    let mut out = Vec::new();

    for path in files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let file_tag = path.file_stem().and_then(|s| s.to_str()).unwrap_or("codex");
        let mut current_model: Option<String> = None;
        let mut prev_total_in: u64 = 0;
        let mut prev_total_out: u64 = 0;
        let mut prev_total_cached: u64 = 0;

        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || !trimmed.starts_with('{') {
                continue;
            }
            let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            let payload = val.get("payload").unwrap_or(&val);

            for candidate in [
                payload.get("model").and_then(|v| v.as_str()),
                payload
                    .get("info")
                    .and_then(|v| v.get("model"))
                    .and_then(|v| v.as_str()),
                val.get("model").and_then(|v| v.as_str()),
            ]
            .into_iter()
            .flatten()
            {
                if !candidate.trim().is_empty() {
                    current_model = Some(candidate.trim().to_string());
                }
            }

            let is_token_event = payload
                .get("type")
                .and_then(|v| v.as_str())
                .map(|t| t == "token_count")
                .unwrap_or(false)
                || payload
                    .get("info")
                    .and_then(|i| i.get("last_token_usage"))
                    .is_some();

            if !is_token_event {
                continue;
            }
            let Some(info) = payload.get("info") else {
                continue;
            };

            let (in_tok, out_tok, cache_tok) = if let Some(last) = info.get("last_token_usage") {
                let raw_in = last
                    .get("input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let cached = last
                    .get("cached_input_tokens")
                    .or_else(|| last.get("cache_read_input_tokens"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let out_t = last
                    .get("output_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                (raw_in.saturating_sub(cached), out_t, cached)
            } else if let Some(total) = info.get("total_token_usage") {
                let t_in = total
                    .get("input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let t_cached = total
                    .get("cached_input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let t_out = total
                    .get("output_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let d_in = t_in.saturating_sub(prev_total_in);
                let d_out = t_out.saturating_sub(prev_total_out);
                let d_cached = t_cached.saturating_sub(prev_total_cached);
                prev_total_in = t_in;
                prev_total_out = t_out;
                prev_total_cached = t_cached;
                (d_in.saturating_sub(d_cached), d_out, d_cached)
            } else {
                continue;
            };

            if in_tok == 0 && out_tok == 0 && cache_tok == 0 {
                continue;
            }

            let recorded_at = normalize_timestamp_str(
                val.get("timestamp")
                    .or_else(|| payload.get("timestamp"))
                    .and_then(|v| v.as_str()),
            );
            let model = current_model
                .clone()
                .unwrap_or_else(|| "codex-unknown".to_string());

            out.push(GatewayRequestLogDto {
                id: format!("session:codex:{file_tag}:{idx}"),
                recorded_at,
                source: "session_log".to_string(),
                client_type: "cli".to_string(),
                app_key: "codex".to_string(),
                app_name: "Codex".to_string(),
                provider_name: "Codex 本地会话".to_string(),
                model,
                method: "POST".to_string(),
                request_path: "/v1/responses".to_string(),
                upstream_host: "api.openai.com".to_string(),
                upstream_url: "https://api.openai.com/v1/responses".to_string(),
                client_ip: "127.0.0.1".to_string(),
                route_type: "local".to_string(),
                route_detail: "本机原生会话采集".to_string(),
                status_code: 200,
                stream: true,
                request_bytes: 0,
                response_bytes: 0,
                total_bytes: 0,
                input_tokens: in_tok,
                output_tokens: out_tok,
                cache_read_tokens: cache_tok,
                cache_creation_tokens: 0,
                cost_usd: None,
                ttft_ms: None,
                duration_ms: 0,
                tokens_per_sec: None,
                error: None,
            });
        }
    }

    out
}

fn scan_claude_sessions(claude_projects_dir: &Path) -> Vec<GatewayRequestLogDto> {
    let files =
        collect_recent_files_by_ext(claude_projects_dir, "jsonl", 4, MAX_SESSION_FILES_PER_TOOL);
    let mut out = Vec::new();

    for path in files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let file_tag = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("claude");

        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || !trimmed.starts_with('{') {
                continue;
            }
            let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            let Some(msg) = val.get("message") else {
                continue;
            };
            let Some(usage) = msg.get("usage") else {
                continue;
            };
            let model = msg
                .get("model")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("claude-unknown")
                .to_string();
            let in_tok = usage
                .get("input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let out_tok = usage
                .get("output_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let cache_read = usage
                .get("cache_read_input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let cache_write = usage
                .get("cache_creation_input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if in_tok == 0 && out_tok == 0 && cache_read == 0 {
                continue;
            }

            let recorded_at =
                normalize_timestamp_str(val.get("timestamp").and_then(|v| v.as_str()));
            let req_id = val
                .get("uuid")
                .and_then(|v| v.as_str())
                .map(|u| format!("session:claude:{u}"))
                .unwrap_or_else(|| format!("session:claude:{file_tag}:{idx}"));

            out.push(GatewayRequestLogDto {
                id: req_id,
                recorded_at,
                source: "session_log".to_string(),
                client_type: "cli".to_string(),
                app_key: "claude".to_string(),
                app_name: "Claude Code".to_string(),
                provider_name: "Claude Code 本地会话".to_string(),
                model,
                method: "POST".to_string(),
                request_path: "/v1/messages".to_string(),
                upstream_host: "api.anthropic.com".to_string(),
                upstream_url: "https://api.anthropic.com/v1/messages".to_string(),
                client_ip: "127.0.0.1".to_string(),
                route_type: "local".to_string(),
                route_detail: "本机原生会话采集".to_string(),
                status_code: 200,
                stream: true,
                request_bytes: 0,
                response_bytes: 0,
                total_bytes: 0,
                input_tokens: in_tok,
                output_tokens: out_tok,
                cache_read_tokens: cache_read,
                cache_creation_tokens: cache_write,
                cost_usd: None,
                ttft_ms: None,
                duration_ms: 0,
                tokens_per_sec: None,
                error: None,
            });
        }
    }

    out
}

fn scan_gemini_sessions(gemini_dir: &Path) -> Vec<GatewayRequestLogDto> {
    let mut files = collect_recent_files_by_ext(
        &gemini_dir.join("tmp"),
        "json",
        5,
        MAX_SESSION_FILES_PER_TOOL,
    );
    files.extend(collect_recent_files_by_ext(
        &gemini_dir.join("sessions"),
        "json",
        4,
        MAX_SESSION_FILES_PER_TOOL,
    ));

    let mut out = Vec::new();
    for path in files {
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if !fname.starts_with("session-") && !path.to_string_lossy().contains("chats") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(messages) = val.get("messages").and_then(|v| v.as_array()) else {
            continue;
        };
        let file_tag = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("gemini");

        for (idx, msg) in messages.iter().enumerate() {
            let model = msg
                .get("model")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let tokens = msg.get("tokens").or_else(|| msg.get("usageMetadata"));
            let (Some(model), Some(tokens)) = (model, tokens) else {
                continue;
            };
            let in_tok = tokens
                .get("input")
                .or_else(|| tokens.get("promptTokenCount"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let out_tok = tokens
                .get("output")
                .or_else(|| tokens.get("candidatesTokenCount"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let cached = tokens
                .get("cached")
                .or_else(|| tokens.get("cachedContentTokenCount"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if in_tok == 0 && out_tok == 0 && cached == 0 {
                continue;
            }
            let recorded_at = normalize_timestamp_str(
                msg.get("timestamp")
                    .or_else(|| val.get("lastUpdated"))
                    .and_then(|v| v.as_str()),
            );

            out.push(GatewayRequestLogDto {
                id: format!("session:gemini:{file_tag}:{idx}"),
                recorded_at,
                source: "session_log".to_string(),
                client_type: "cli".to_string(),
                app_key: "gemini".to_string(),
                app_name: "Gemini CLI".to_string(),
                provider_name: "Gemini CLI 本地会话".to_string(),
                model: model.to_string(),
                method: "POST".to_string(),
                request_path: format!("/v1beta/models/{model}:streamGenerateContent"),
                upstream_host: "generativelanguage.googleapis.com".to_string(),
                upstream_url: format!(
                    "https://generativelanguage.googleapis.com/v1beta/models/{model}:streamGenerateContent"
                ),
                client_ip: "127.0.0.1".to_string(),
                route_type: "local".to_string(),
                route_detail: "本机原生会话采集".to_string(),
                status_code: 200,
                stream: true,
                request_bytes: 0,
                response_bytes: 0,
                total_bytes: 0,
                input_tokens: in_tok,
                output_tokens: out_tok,
                cache_read_tokens: cached,
                cache_creation_tokens: 0,
                cost_usd: None,
                ttft_ms: None,
                duration_ms: 0,
                tokens_per_sec: None,
                error: None,
            });
        }
    }
    out
}

fn extract_base_url_from_json(val: &Value) -> Option<String> {
    let env_keys = [
        "ANTHROPIC_BASE_URL",
        "OPENAI_BASE_URL",
        "OPENAI_API_BASE",
        "GOOGLE_GEMINI_BASE_URL",
        "GEMINI_API_BASE_URL",
        "BASE_URL",
        "base_url",
        "baseUrl",
    ];
    if let Some(env_obj) = val.get("env").and_then(|v| v.as_object()) {
        for k in env_keys {
            if let Some(s) = env_obj.get(k).and_then(|v| v.as_str()) {
                if !s.trim().is_empty() {
                    return Some(s.trim().to_string());
                }
            }
        }
    }
    for k in env_keys {
        if let Some(s) = val.get(k).and_then(|v| v.as_str()) {
            if !s.trim().is_empty() {
                return Some(s.trim().to_string());
            }
        }
    }
    None
}

fn extract_model_from_json(val: &Value) -> Option<String> {
    let model_keys = [
        "ANTHROPIC_MODEL",
        "ANTHROPIC_DEFAULT_SONNET_MODEL",
        "ANTHROPIC_DEFAULT_OPUS_MODEL",
        "OPENAI_MODEL",
        "GEMINI_MODEL",
        "model",
        "default_model",
    ];
    if let Some(env_obj) = val.get("env").and_then(|v| v.as_object()) {
        for k in model_keys {
            if let Some(s) = env_obj.get(k).and_then(|v| v.as_str()) {
                if !s.trim().is_empty() {
                    return Some(s.trim().to_string());
                }
            }
        }
    }
    for k in model_keys {
        if let Some(s) = val.get(k).and_then(|v| v.as_str()) {
            if !s.trim().is_empty() {
                return Some(s.trim().to_string());
            }
        }
    }
    None
}

pub(crate) fn parse_toml_string_field(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((lhs, rhs)) = trimmed.split_once('=') {
            if lhs.trim() == key {
                let cleaned = rhs
                    .split('#')
                    .next()
                    .unwrap_or(rhs)
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'');
                if !cleaned.is_empty() {
                    return Some(cleaned.to_string());
                }
            }
        }
    }
    None
}

pub(crate) fn parse_dotenv_field(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let body = trimmed.strip_prefix("export ").unwrap_or(trimmed).trim();
        if let Some((lhs, rhs)) = body.split_once('=') {
            if lhs.trim() == key {
                let cleaned = rhs.trim().trim_matches('"').trim_matches('\'');
                if !cleaned.is_empty() {
                    return Some(cleaned.to_string());
                }
            }
        }
    }
    None
}

// ------------------------------------------------------------------ HTTP 转发网关核心

struct ReceiverStream {
    rx: mpsc::Receiver<Result<axum::body::Bytes, std::io::Error>>,
}

impl Stream for ReceiverStream {
    type Item = Result<axum::body::Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

pub fn build_router(shared: Arc<GatewayShared>) -> Router {
    Router::new()
        .route("/health", get(handle_health))
        .route(
            "/ingest/web",
            post(handle_web_ingest).options(handle_web_ingest_options),
        )
        .route("/proxy/{app_key}", any(handle_proxy_root))
        .route("/proxy/{app_key}/{*rest}", any(handle_proxy_path))
        .route("/{*rest}", any(handle_auto_route))
        .with_state(shared)
}

pub async fn serve_with_ready<F>(
    shared: Arc<GatewayShared>,
    status: Arc<Mutex<GatewayStatusDto>>,
    shutdown: F,
    ready_tx: Option<oneshot::Sender<()>>,
) where
    F: Future<Output = ()> + Send + 'static,
{
    let (host, port) = shared
        .config
        .read()
        .map(|c| (sanitize_gateway_host(&c.host), c.port))
        .unwrap_or_else(|_| ("127.0.0.1".to_string(), DEFAULT_GATEWAY_PORT));
    let addr = format!("{host}:{port}");
    let base_url = format!("http://{addr}");

    let listener = match bind_with_retry(&addr).await {
        Ok(l) => l,
        Err(e) => {
            if let Ok(mut st) = status.lock() {
                st.running = false;
                st.host = host;
                st.port = port;
                st.base_url = base_url;
                st.error = Some(format!(
                    "绑定本地网关端口 {addr} 失败（可能被其他程序占用）: {e}"
                ));
                st.started_at = None;
            }
            if let Some(tx) = ready_tx {
                let _ = tx.send(());
            }
            return;
        }
    };

    if let Ok(mut st) = status.lock() {
        st.running = true;
        st.host = host;
        st.port = port;
        st.base_url = base_url;
        st.error = None;
        st.started_at = Some(Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
    }
    if let Some(tx) = ready_tx {
        let _ = tx.send(());
    }

    let app = build_router(shared);
    let serve_res = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown)
    .await;

    if let Ok(mut st) = status.lock() {
        st.running = false;
        st.started_at = None;
        if let Err(e) = serve_res {
            st.error = Some(format!("本地流量网关异常退出: {e}"));
        }
    }
}

async fn bind_with_retry(addr: &str) -> std::io::Result<TcpListener> {
    let mut last_err = None;
    for attempt in 0..8 {
        match TcpListener::bind(addr).await {
            Ok(l) => return Ok(l),
            Err(e) => {
                last_err = Some(e);
                if attempt < 7 {
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("bind failed")))
}

async fn handle_health(AxumState(shared): AxumState<Arc<GatewayShared>>) -> impl IntoResponse {
    let cfg = shared.config.read().map(|c| c.clone()).unwrap_or_default();
    let routes: Vec<Value> = cfg
        .routes
        .iter()
        .map(|r| {
            json!({
                "appKey": r.app_key,
                "appName": r.app_name,
                "providerName": r.provider_name,
                "upstreamUrl": r.upstream_url,
                "enabled": r.enabled,
            })
        })
        .collect();
    Json(json!({
        "ok": true,
        "service": "worksinan-traffic-gateway",
        "host": cfg.host,
        "port": cfg.port,
        "webIngestEndpoint": format!("http://{}:{}/ingest/web", cfg.host, cfg.port),
        "routes": routes,
    }))
}

pub(crate) fn is_allowed_web_origin(origin: &str) -> bool {
    let trimmed = origin.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return false;
    }
    if ALLOWED_WEB_INGEST_ORIGINS
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(trimmed))
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("http://127.0.0.1:")
        || lower.starts_with("http://localhost:")
        || lower == "http://127.0.0.1"
        || lower == "http://localhost"
}

fn build_web_cors_headers(origin: Option<&str>) -> HeaderMap {
    let mut map = HeaderMap::new();
    if let Some(o) = origin.filter(|o| is_allowed_web_origin(o)) {
        if let Ok(val) = HeaderValue::from_str(o) {
            map.insert("access-control-allow-origin", val);
        }
    }
    map.insert(
        "access-control-allow-methods",
        HeaderValue::from_static("POST, OPTIONS"),
    );
    map.insert(
        "access-control-allow-headers",
        HeaderValue::from_static("content-type"),
    );
    map.insert("access-control-max-age", HeaderValue::from_static("600"));
    map
}

fn infer_web_app_key(site_host: &str, request_url: &str, explicit: Option<&str>) -> String {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return normalize_app_key(raw);
    }
    let combined = format!("{site_host} {request_url}").to_ascii_lowercase();
    if combined.contains("gemini.google")
        || combined.contains("aistudio.google")
        || combined.contains("bardfrontendservice")
        || combined.contains("generativelanguage.googleapis")
    {
        "gemini_web".to_string()
    } else if combined.contains("chatgpt.com") || combined.contains("chat.openai") {
        "chatgpt_web".to_string()
    } else if combined.contains("claude.ai") {
        "claude_web".to_string()
    } else if combined.contains("deepseek.com") {
        "deepseek_web".to_string()
    } else if combined.contains("perplexity.ai") {
        "perplexity_web".to_string()
    } else if combined.contains("grok.com") {
        "grok".to_string()
    } else if combined.contains("kimi.") {
        "kimi".to_string()
    } else {
        "web_ai".to_string()
    }
}

async fn handle_web_ingest_options(headers: HeaderMap) -> Response {
    let origin = headers.get("origin").and_then(|v| v.to_str().ok());
    if let Some(o) = origin {
        if !is_allowed_web_origin(o) {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    (StatusCode::NO_CONTENT, build_web_cors_headers(origin)).into_response()
}

async fn handle_web_ingest(
    AxumState(shared): AxumState<Arc<GatewayShared>>,
    headers: HeaderMap,
    Json(payload): Json<WebIngestPayload>,
) -> Response {
    let origin = headers.get("origin").and_then(|v| v.to_str().ok());
    if let Some(o) = origin {
        if !is_allowed_web_origin(o) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "Origin 不在允许的 AI Web 白名单中" })),
            )
                .into_response();
        }
    }
    let cors = build_web_cors_headers(origin);

    let raw_url = payload
        .request_url
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_string();
    let sanitized_url = strip_query_secrets(&raw_url);
    let site_host = payload
        .site_host
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| extract_host_from_url(&sanitized_url))
        .or_else(|| origin.and_then(extract_host_from_url))
        .unwrap_or_else(|| "web".to_string());

    let app_key = infer_web_app_key(&site_host, &sanitized_url, payload.app_key.as_deref());
    let app_name = payload
        .app_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| display_name_for_app(&app_key));

    let request_path = payload
        .request_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if let Some((_, rest)) = sanitized_url.split_once("://") {
                if let Some((_, path)) = rest.split_once('/') {
                    return format!("/{path}");
                }
            }
            "/".to_string()
        });

    let model = payload
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("web-auto")
        .to_string();

    let request_bytes = payload.request_bytes.unwrap_or(0);
    let response_bytes = payload.response_bytes.unwrap_or(0);
    let output_tokens = payload.output_tokens.unwrap_or(0);
    let duration_ms = payload.duration_ms.unwrap_or(0);
    let ttft_ms = payload.ttft_ms;
    let tokens_per_sec = compute_tokens_per_sec(output_tokens, duration_ms, ttft_ms);
    let (route_type, route_detail) = classify_gateway_outbound(&site_host, &sanitized_url);

    let entry = GatewayRequestLogDto {
        id: format!("web:{}", uuid::Uuid::new_v4()),
        recorded_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        source: "web_ingest".to_string(),
        client_type: "web".to_string(),
        app_key,
        app_name,
        provider_name: format!("浏览器 Web ({site_host})"),
        model,
        method: payload
            .method
            .as_deref()
            .unwrap_or("POST")
            .to_ascii_uppercase(),
        request_path,
        upstream_host: site_host,
        upstream_url: sanitized_url,
        client_ip: "127.0.0.1".to_string(),
        route_type,
        route_detail,
        status_code: payload.status_code.unwrap_or(200),
        stream: payload.stream.unwrap_or(true),
        request_bytes,
        response_bytes,
        total_bytes: request_bytes.saturating_add(response_bytes),
        input_tokens: payload.input_tokens.unwrap_or(0),
        output_tokens,
        cache_read_tokens: payload.cache_read_tokens.unwrap_or(0),
        cache_creation_tokens: 0,
        cost_usd: None,
        ttft_ms,
        duration_ms,
        tokens_per_sec,
        error: payload.error,
    };

    if let Ok(mut rt) = shared.runtime.lock() {
        rt.push_log(entry);
    }

    (StatusCode::OK, cors, Json(json!({ "ok": true }))).into_response()
}

async fn handle_proxy_root(
    AxumState(shared): AxumState<Arc<GatewayShared>>,
    AxumPath(app_key): AxumPath<String>,
    req: Request,
) -> Response {
    forward_request(
        shared,
        Some(normalize_app_key(&app_key)),
        String::new(),
        req,
    )
    .await
}

async fn handle_proxy_path(
    AxumState(shared): AxumState<Arc<GatewayShared>>,
    AxumPath((app_key, rest)): AxumPath<(String, String)>,
    req: Request,
) -> Response {
    forward_request(shared, Some(normalize_app_key(&app_key)), rest, req).await
}

async fn handle_auto_route(
    AxumState(shared): AxumState<Arc<GatewayShared>>,
    AxumPath(rest): AxumPath<String>,
    req: Request,
) -> Response {
    let header_app = req
        .headers()
        .get("x-worksinan-app")
        .and_then(|v| v.to_str().ok())
        .map(normalize_app_key);
    forward_request(shared, header_app, rest, req).await
}

async fn forward_request(
    shared: Arc<GatewayShared>,
    explicit_app: Option<String>,
    rest_path: String,
    req: Request,
) -> Response {
    let started = Instant::now();
    let recorded_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let method = req.method().clone();
    let query = req.uri().query().map(str::to_string);
    let headers = req.headers().clone();
    let client_ip = req
        .extensions()
        .get::<axum::extract::ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip().to_string())
        .unwrap_or_else(|| "127.0.0.1".to_string());

    let normalized_path = if rest_path.is_empty() {
        "/".to_string()
    } else if rest_path.starts_with('/') {
        rest_path
    } else {
        format!("/{rest_path}")
    };

    let app_key =
        explicit_app.unwrap_or_else(|| infer_app_key_from_path(&normalized_path, &headers));
    let route = resolve_route(&shared.config, &app_key);
    let Some(route) = route else {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({
                "error": format!("未找到或已禁用应用路由: {app_key}")
            })),
        )
            .into_response();
    };

    let body_bytes = match axum::body::to_bytes(req.into_body(), MAX_BODY_BYTES).await {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "error": format!("读取请求体失败: {e}") })),
            )
                .into_response();
        }
    };
    let request_bytes = body_bytes.len() as u64;

    // 从请求体 / Gemini URL 提取模型名与是否流式
    let req_meta = extract_request_meta(
        &normalized_path,
        &body_bytes,
        route.default_model.as_deref(),
    );

    // 拼接上游 URL（如果 upstream_url 已包含 /v1 且 normalized_path 以 /v1/ 开头，避免重复 /v1/v1）
    let target_url = build_upstream_url(&route.upstream_url, &normalized_path, query.as_deref());
    let sanitized_log_url = strip_query_secrets(&target_url);
    let upstream_host =
        extract_host_from_url(&target_url).unwrap_or_else(|| route.upstream_url.clone());
    let (route_type, route_detail) = classify_gateway_outbound(&upstream_host, &route.upstream_url);

    let reqwest_method =
        reqwest::Method::from_bytes(method.as_str().as_bytes()).unwrap_or(reqwest::Method::POST);
    let mut outbound = shared.client.request(reqwest_method, &target_url);

    for (name, val) in &headers {
        if is_hop_by_hop_header(name.as_str()) {
            continue;
        }
        outbound = outbound.header(name.as_str(), val.as_bytes());
    }
    if !body_bytes.is_empty() {
        outbound = outbound.body(body_bytes);
    }

    let upstream_resp = match outbound.send().await {
        Ok(resp) => resp,
        Err(e) => {
            let duration_ms = started.elapsed().as_millis() as u64;
            let err_msg = format!("上游请求失败: {e}");
            if let Ok(mut rt) = shared.runtime.lock() {
                rt.push_log(GatewayRequestLogDto {
                    id: uuid::Uuid::new_v4().to_string(),
                    recorded_at,
                    source: "gateway".to_string(),
                    client_type: "cli".to_string(),
                    app_key: route.app_key.clone(),
                    app_name: route.app_name.clone(),
                    provider_name: route.provider_name.clone(),
                    model: req_meta.model.clone(),
                    method: method.to_string(),
                    request_path: normalized_path,
                    upstream_host,
                    upstream_url: sanitized_log_url,
                    client_ip,
                    route_type,
                    route_detail,
                    status_code: 502,
                    stream: req_meta.stream,
                    request_bytes,
                    response_bytes: 0,
                    total_bytes: request_bytes,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read_tokens: 0,
                    cache_creation_tokens: 0,
                    cost_usd: None,
                    ttft_ms: None,
                    duration_ms,
                    tokens_per_sec: None,
                    error: Some(err_msg.clone()),
                });
            }
            return (StatusCode::BAD_GATEWAY, Json(json!({ "error": err_msg }))).into_response();
        }
    };

    let status_code = upstream_resp.status().as_u16();
    let axum_status = StatusCode::from_u16(status_code).unwrap_or(StatusCode::OK);
    let resp_headers = upstream_resp.headers().clone();
    let is_sse = resp_headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.to_ascii_lowercase().contains("text/event-stream"))
        .unwrap_or(req_meta.stream);

    // 实时流式透传：边向下游发送 chunk，边在后台解析 TTFT / 流量字节 / 模型 / Token 用量
    let (tx, rx) = mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(32);
    let runtime_arc = shared.runtime.clone();
    let log_ctx = PendingLogContext {
        recorded_at,
        route,
        initial_model: req_meta.model,
        method: method.to_string(),
        request_path: normalized_path,
        upstream_host,
        upstream_url: sanitized_log_url,
        client_ip,
        route_type,
        route_detail,
        status_code,
        stream: is_sse,
        request_bytes,
        started,
    };

    tokio::spawn(async move {
        let mut resp = upstream_resp;
        let mut response_bytes = 0u64;
        let mut ttft_ms: Option<u64> = None;
        let mut inspector = UsageInspector::new(is_sse);
        let mut stream_err: Option<String> = None;

        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if !chunk.is_empty() && ttft_ms.is_none() {
                        ttft_ms = Some(log_ctx.started.elapsed().as_millis() as u64);
                    }
                    response_bytes = response_bytes.saturating_add(chunk.len() as u64);
                    inspector.feed(&chunk);
                    if tx.send(Ok(chunk)).await.is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    stream_err = Some(format!("流式读取中断: {e}"));
                    let _ = tx.send(Err(std::io::Error::other(e.to_string()))).await;
                    break;
                }
            }
        }

        let summary = inspector.finish();
        let duration_ms = log_ctx.started.elapsed().as_millis() as u64;
        let final_model = summary
            .model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or(log_ctx.initial_model);
        let tokens_per_sec = compute_tokens_per_sec(summary.output_tokens, duration_ms, ttft_ms);

        if let Ok(mut rt) = runtime_arc.lock() {
            rt.push_log(GatewayRequestLogDto {
                id: uuid::Uuid::new_v4().to_string(),
                recorded_at: log_ctx.recorded_at,
                source: "gateway".to_string(),
                client_type: "cli".to_string(),
                app_key: log_ctx.route.app_key,
                app_name: log_ctx.route.app_name,
                provider_name: log_ctx.route.provider_name,
                model: final_model,
                method: log_ctx.method,
                request_path: log_ctx.request_path,
                upstream_host: log_ctx.upstream_host,
                upstream_url: log_ctx.upstream_url,
                client_ip: log_ctx.client_ip,
                route_type: log_ctx.route_type,
                route_detail: log_ctx.route_detail,
                status_code: log_ctx.status_code,
                stream: log_ctx.stream,
                request_bytes: log_ctx.request_bytes,
                response_bytes,
                total_bytes: log_ctx.request_bytes.saturating_add(response_bytes),
                input_tokens: summary.input_tokens,
                output_tokens: summary.output_tokens,
                cache_read_tokens: summary.cache_read_tokens,
                cache_creation_tokens: summary.cache_creation_tokens,
                cost_usd: None,
                ttft_ms,
                duration_ms,
                tokens_per_sec,
                error: stream_err,
            });
        }
    });

    let mut builder = Response::builder().status(axum_status);
    for (name, val) in &resp_headers {
        if is_hop_by_hop_header(name.as_str()) {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(name.as_str().as_bytes()),
            HeaderValue::from_bytes(val.as_bytes()),
        ) {
            builder = builder.header(hn, hv);
        }
    }

    builder
        .body(Body::from_stream(ReceiverStream { rx }))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

struct PendingLogContext {
    recorded_at: String,
    route: GatewayRoute,
    initial_model: String,
    method: String,
    request_path: String,
    upstream_host: String,
    upstream_url: String,
    client_ip: String,
    route_type: String,
    route_detail: String,
    status_code: u16,
    stream: bool,
    request_bytes: u64,
    started: Instant,
}

fn is_hop_by_hop_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "host"
            | "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailers"
            | "transfer-encoding"
            | "upgrade"
            | "content-length"
    )
}

pub(crate) fn infer_app_key_from_path(path: &str, headers: &HeaderMap) -> String {
    if headers.contains_key("anthropic-version") || headers.contains_key("x-api-key") {
        return "claude".to_string();
    }
    if headers.contains_key("x-goog-api-key")
        || path.contains("/v1beta/")
        || path.contains(":generateContent")
        || path.contains(":streamGenerateContent")
    {
        return "gemini".to_string();
    }
    if path.starts_with("/v1/messages") || path.starts_with("/messages") {
        return "claude".to_string();
    }
    "codex".to_string()
}

fn resolve_route(config: &Arc<RwLock<GatewayConfig>>, app_key: &str) -> Option<GatewayRoute> {
    let guard = config.read().ok()?;
    guard
        .routes
        .iter()
        .find(|r| r.app_key == app_key && r.enabled)
        .cloned()
}

pub(crate) fn build_upstream_url(base: &str, path: &str, query: Option<&str>) -> String {
    let base_trimmed = base.trim_end_matches('/');
    let effective_path = if base_trimmed.ends_with("/v1") && path.starts_with("/v1/") {
        &path[3..]
    } else if base_trimmed.ends_with("/v1beta") && path.starts_with("/v1beta/") {
        &path[7..]
    } else {
        path
    };
    let mut url = format!("{base_trimmed}{effective_path}");
    if let Some(q) = query {
        if !q.is_empty() {
            url.push('?');
            url.push_str(q);
        }
    }
    url
}

fn strip_query_secrets(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let k = pair.split('=').next().unwrap_or("").to_ascii_lowercase();
            !matches!(
                k.as_str(),
                "key" | "api_key" | "apikey" | "token" | "access_token"
            )
        })
        .collect();
    if kept.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", kept.join("&"))
    }
}

fn extract_host_from_url(url: &str) -> Option<String> {
    let without_scheme = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = without_scheme.split('/').next()?.trim();
    if authority.is_empty() {
        None
    } else {
        Some(authority.to_string())
    }
}

fn classify_gateway_outbound(upstream_host: &str, upstream_url: &str) -> (String, String) {
    let host_only = upstream_host
        .split(':')
        .next()
        .unwrap_or(upstream_host)
        .trim();
    if host_only == "127.0.0.1" || host_only == "::1" || host_only.eq_ignore_ascii_case("localhost")
    {
        return (
            "local".to_string(),
            format!("本地级联转发 ({upstream_host})"),
        );
    }
    if let Ok(ip) = host_only.parse::<IpAddr>() {
        if ip.is_loopback() {
            return (
                "local".to_string(),
                format!("本地级联转发 ({upstream_host})"),
            );
        }
    }
    // 检查环境变量代理
    for env_key in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        if let Ok(proxy_val) = std::env::var(env_key) {
            let trimmed = proxy_val.trim();
            if !trimmed.is_empty() {
                let clean = trimmed
                    .split_once("://")
                    .map(|(_, r)| r)
                    .unwrap_or(trimmed)
                    .trim_end_matches('/');
                return ("proxy".to_string(), format!("经代理转发 ({clean})"));
            }
        }
    }
    if upstream_url.starts_with("https://") {
        ("direct".to_string(), format!("直连上游 ({upstream_host})"))
    } else {
        ("direct".to_string(), format!("HTTP 直连 ({upstream_host})"))
    }
}

// ------------------------------------------------------------------ 模型与 Token 解析器

#[derive(Debug, Clone)]
pub(crate) struct RequestMeta {
    pub model: String,
    pub stream: bool,
}

pub(crate) fn extract_request_meta(
    path: &str,
    body: &[u8],
    default_model: Option<&str>,
) -> RequestMeta {
    let mut model: Option<String> = None;
    let mut stream = path.contains("streamGenerateContent") || path.contains("alt=sse");

    // 1. 尝试从 JSON 请求体提取 model 和 stream（覆盖 Anthropic / OpenAI / DeepSeek / Responses API）
    if !body.is_empty() {
        if let Ok(val) = serde_json::from_slice::<Value>(body) {
            if let Some(m) = val.get("model").and_then(|v| v.as_str()) {
                if !m.trim().is_empty() {
                    model = Some(m.trim().to_string());
                }
            }
            if let Some(s) = val.get("stream").and_then(|v| v.as_bool()) {
                stream = s;
            }
        }
    }

    // 2. 尝试从 Gemini URL 路径提取模型名：/v1beta/models/gemini-2.5-pro:streamGenerateContent
    if model.is_none() {
        if let Some(idx) = path.find("/models/") {
            let after = &path[idx + "/models/".len()..];
            let candidate = after.split([':', '/', '?']).next().unwrap_or("").trim();
            if !candidate.is_empty() {
                model = Some(candidate.to_string());
            }
        }
    }

    RequestMeta {
        model: model
            .or_else(|| default_model.map(str::to_string))
            .unwrap_or_else(|| "unknown".to_string()),
        stream,
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct ParsedUsage {
    pub model: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
}

pub(crate) struct UsageInspector {
    is_sse: bool,
    sse_line_buf: Vec<u8>,
    json_buf: Vec<u8>,
    usage: ParsedUsage,
}

impl UsageInspector {
    pub(crate) fn new(is_sse: bool) -> Self {
        Self {
            is_sse,
            sse_line_buf: Vec::new(),
            json_buf: Vec::new(),
            usage: ParsedUsage::default(),
        }
    }

    pub(crate) fn feed(&mut self, chunk: &[u8]) {
        if self.is_sse {
            for &b in chunk {
                if b == b'\n' {
                    self.flush_sse_line();
                } else if self.sse_line_buf.len() < 256 * 1024 {
                    self.sse_line_buf.push(b);
                }
            }
        } else if self.json_buf.len() < MAX_JSON_INSPECT_BYTES {
            let remain = MAX_JSON_INSPECT_BYTES - self.json_buf.len();
            let take = remain.min(chunk.len());
            self.json_buf.extend_from_slice(&chunk[..take]);
        }
    }

    fn flush_sse_line(&mut self) {
        let line = String::from_utf8_lossy(&self.sse_line_buf);
        let trimmed = line.trim();
        if let Some(data) = trimmed.strip_prefix("data:") {
            let payload = data.trim();
            if !payload.is_empty() && payload != "[DONE]" {
                if let Ok(val) = serde_json::from_str::<Value>(payload) {
                    apply_usage_from_json(&val, &mut self.usage);
                }
            }
        }
        self.sse_line_buf.clear();
    }

    pub(crate) fn finish(mut self) -> ParsedUsage {
        if self.is_sse {
            if !self.sse_line_buf.is_empty() {
                self.flush_sse_line();
            }
        } else if !self.json_buf.is_empty() {
            if let Ok(val) = serde_json::from_slice::<Value>(&self.json_buf) {
                apply_usage_from_json(&val, &mut self.usage);
            }
        }
        self.usage
    }
}

fn apply_usage_from_json(val: &Value, out: &mut ParsedUsage) {
    // 1. 提取响应中的精确模型 ID
    if let Some(m) = val.get("model").and_then(|v| v.as_str()) {
        if !m.trim().is_empty() {
            out.model = Some(m.trim().to_string());
        }
    }
    if let Some(m) = val
        .get("message")
        .and_then(|v| v.get("model"))
        .and_then(|v| v.as_str())
    {
        if !m.trim().is_empty() {
            out.model = Some(m.trim().to_string());
        }
    }
    if let Some(m) = val
        .get("response")
        .and_then(|v| v.get("model"))
        .and_then(|v| v.as_str())
    {
        if !m.trim().is_empty() {
            out.model = Some(m.trim().to_string());
        }
    }
    if let Some(m) = val.get("modelVersion").and_then(|v| v.as_str()) {
        if !m.trim().is_empty() {
            out.model = Some(m.trim().to_string());
        }
    }

    // 2. Anthropic SSE message_start.message.usage / message_delta.usage / JSON usage
    if let Some(u) = val.get("message").and_then(|v| v.get("usage")) {
        merge_usage_object(u, out);
    }
    // 3. OpenAI Responses API response.completed -> response.usage
    if let Some(u) = val.get("response").and_then(|v| v.get("usage")) {
        merge_usage_object(u, out);
    }
    // 4. OpenAI Chat Completions / Anthropic top-level usage
    if let Some(u) = val.get("usage") {
        merge_usage_object(u, out);
    }
    // 5. Gemini usageMetadata
    if let Some(u) = val.get("usageMetadata") {
        if let Some(v) = u.get("promptTokenCount").and_then(|x| x.as_u64()) {
            out.input_tokens = out.input_tokens.max(v);
        }
        if let Some(v) = u.get("candidatesTokenCount").and_then(|x| x.as_u64()) {
            out.output_tokens = out.output_tokens.max(v);
        }
        if let Some(v) = u.get("cachedContentTokenCount").and_then(|x| x.as_u64()) {
            out.cache_read_tokens = out.cache_read_tokens.max(v);
        }
    }
}

fn merge_usage_object(u: &Value, out: &mut ParsedUsage) {
    if let Some(v) = u
        .get("input_tokens")
        .or_else(|| u.get("prompt_tokens"))
        .and_then(|x| x.as_u64())
    {
        out.input_tokens = out.input_tokens.max(v);
    }
    if let Some(v) = u
        .get("output_tokens")
        .or_else(|| u.get("completion_tokens"))
        .and_then(|x| x.as_u64())
    {
        out.output_tokens = out.output_tokens.max(v);
    }
    if let Some(v) = u
        .get("cache_read_input_tokens")
        .or_else(|| u.get("cache_read_tokens"))
        .and_then(|x| x.as_u64())
    {
        out.cache_read_tokens = out.cache_read_tokens.max(v);
    }
    if let Some(v) = u
        .get("input_tokens_details")
        .or_else(|| u.get("prompt_tokens_details"))
        .and_then(|d| d.get("cached_tokens"))
        .and_then(|x| x.as_u64())
    {
        out.cache_read_tokens = out.cache_read_tokens.max(v);
    }
    if let Some(v) = u
        .get("cache_creation_input_tokens")
        .or_else(|| u.get("cache_creation_tokens"))
        .and_then(|x| x.as_u64())
    {
        out.cache_creation_tokens = out.cache_creation_tokens.max(v);
    }
}

// ------------------------------------------------------------------ 辅助聚合函数

pub fn build_active_model_hints(
    logs: &[GatewayRequestLogDto],
    routes: &[GatewayRoute],
) -> Vec<ActiveModelHintDto> {
    let mut seen: HashMap<String, ActiveModelHintDto> = HashMap::new();

    for log in logs {
        if log.model.trim().is_empty() || log.model == "unknown" || log.model == "web-auto" {
            continue;
        }
        seen.entry(log.app_key.clone())
            .or_insert_with(|| ActiveModelHintDto {
                app_key: log.app_key.clone(),
                app_name: log.app_name.clone(),
                client_type: log.client_type.clone(),
                model: log.model.clone(),
                provider_name: log.provider_name.clone(),
                source: log.source.clone(),
                last_seen_at: log.recorded_at.clone(),
            });
    }

    for r in routes {
        if let Some(m) = r.default_model.as_deref().filter(|s| !s.trim().is_empty()) {
            seen.entry(r.app_key.clone())
                .or_insert_with(|| ActiveModelHintDto {
                    app_key: r.app_key.clone(),
                    app_name: r.app_name.clone(),
                    client_type: "cli".to_string(),
                    model: m.to_string(),
                    provider_name: r.provider_name.clone(),
                    source: r.source.clone(),
                    last_seen_at: "配置默认".to_string(),
                });
        }
    }

    let mut list: Vec<ActiveModelHintDto> = seen.into_values().collect();
    list.sort_by(|a, b| a.app_name.cmp(&b.app_name));
    list
}

fn compute_tokens_per_sec(
    output_tokens: u64,
    duration_ms: u64,
    ttft_ms: Option<u64>,
) -> Option<f64> {
    if output_tokens == 0 || duration_ms == 0 {
        return None;
    }
    let gen_ms = match ttft_ms {
        Some(t) if duration_ms > t => duration_ms - t,
        _ => duration_ms,
    };
    if gen_ms == 0 {
        return None;
    }
    let rate = (output_tokens as f64) / (gen_ms as f64 / 1000.0);
    Some((rate * 10.0).round() / 10.0)
}

fn normalize_timestamp_str(raw: Option<&str>) -> String {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    };
    if let Ok(num) = text.parse::<i64>() {
        let secs = if num > 10_000_000_000 {
            num / 1000
        } else {
            num
        };
        if let Some(dt) = Local.timestamp_opt(secs, 0).single() {
            return dt.format("%Y-%m-%d %H:%M:%S").to_string();
        }
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        return dt
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
    }
    text.replace('T', " ").chars().take(19).collect()
}

// ------------------------------------------------------------------ 单元测试

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn extracts_models_from_anthropic_openai_and_gemini() {
        let anthropic_body =
            br#"{"model":"claude-sonnet-4-5-20250929","stream":true,"messages":[]}"#;
        let meta = extract_request_meta("/v1/messages", anthropic_body, None);
        assert_eq!(meta.model, "claude-sonnet-4-5-20250929");
        assert!(meta.stream);

        let openai_body = br#"{"model":"gpt-6.2-astra","input":"hello"}"#;
        let meta = extract_request_meta("/v1/responses", openai_body, None);
        assert_eq!(meta.model, "gpt-6.2-astra");
        assert!(!meta.stream);

        let gemini_meta = extract_request_meta(
            "/v1beta/models/gemini-2.5-pro:streamGenerateContent",
            b"{}",
            None,
        );
        assert_eq!(gemini_meta.model, "gemini-2.5-pro");
        assert!(gemini_meta.stream);
    }

    #[test]
    fn parses_sse_usage_for_anthropic_and_openai_responses() {
        let mut inspector = UsageInspector::new(true);
        inspector.feed(
            b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-opus-4-1\",\"usage\":{\"input_tokens\":1200,\"cache_read_input_tokens\":5000}}}\n\n",
        );
        inspector.feed(
            b"event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":340}}\n\n",
        );
        let usage = inspector.finish();
        assert_eq!(usage.model.as_deref(), Some("claude-opus-4-1"));
        assert_eq!(usage.input_tokens, 1200);
        assert_eq!(usage.output_tokens, 340);
        assert_eq!(usage.cache_read_tokens, 5000);

        let mut resp_inspector = UsageInspector::new(true);
        resp_inspector.feed(
            b"data: {\"type\":\"response.completed\",\"response\":{\"model\":\"gpt-6.2-astra\",\"usage\":{\"input_tokens\":6919,\"output_tokens\":640,\"input_tokens_details\":{\"cached_tokens\":68100}}}}\n\ndata: [DONE]\n",
        );
        let rusage = resp_inspector.finish();
        assert_eq!(rusage.model.as_deref(), Some("gpt-6.2-astra"));
        assert_eq!(rusage.input_tokens, 6919);
        assert_eq!(rusage.output_tokens, 640);
        assert_eq!(rusage.cache_read_tokens, 68100);
    }

    #[test]
    fn collects_native_codex_claude_and_gemini_session_logs() {
        let dir = tempdir().unwrap();

        let codex_dir = dir.path().join(".codex/sessions/2026/12/08");
        std::fs::create_dir_all(&codex_dir).unwrap();
        std::fs::write(
            codex_dir.join("rollout-test.jsonl"),
            "{\"timestamp\":\"2026-12-08T10:00:00Z\",\"payload\":{\"type\":\"turn_context\",\"model\":\"gpt-6.2-astra\"}}\n\
             {\"timestamp\":\"2026-12-08T10:00:05Z\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":12000,\"cached_input_tokens\":8000,\"output_tokens\":540}}}}\n",
        )
        .unwrap();

        let claude_dir = dir.path().join(".claude/projects/demo");
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::write(
            claude_dir.join("conv-1.jsonl"),
            "{\"uuid\":\"u1\",\"timestamp\":\"2026-12-08T10:01:00Z\",\"message\":{\"model\":\"claude-sonnet-4-5\",\"usage\":{\"input_tokens\":2400,\"output_tokens\":310,\"cache_read_input_tokens\":6000}}}\n",
        )
        .unwrap();

        let gemini_dir = dir.path().join(".gemini/tmp/proj/chats");
        std::fs::create_dir_all(&gemini_dir).unwrap();
        std::fs::write(
            gemini_dir.join("session-2026.json"),
            r#"{"lastUpdated":"2026-12-08T10:02:00Z","messages":[{"model":"gemini-2.5-pro","timestamp":"2026-12-08T10:02:00Z","tokens":{"input":1800,"output":420,"cached":900}}]}"#,
        )
        .unwrap();

        let (logs, sources) = collect_local_session_logs_in_home(dir.path(), 50);
        assert_eq!(sources.len(), 3);
        assert_eq!(logs.len(), 3);

        let codex = logs.iter().find(|l| l.app_key == "codex").unwrap();
        assert_eq!(codex.model, "gpt-6.2-astra");
        assert_eq!(codex.input_tokens, 4000);
        assert_eq!(codex.cache_read_tokens, 8000);
        assert_eq!(codex.output_tokens, 540);

        let claude = logs.iter().find(|l| l.app_key == "claude").unwrap();
        assert_eq!(claude.model, "claude-sonnet-4-5");

        let gemini = logs.iter().find(|l| l.app_key == "gemini").unwrap();
        assert_eq!(gemini.model, "gemini-2.5-pro");
    }

    #[test]
    fn validates_web_ingest_origin_whitelist_and_app_inference() {
        assert!(is_allowed_web_origin("https://gemini.google.com"));
        assert!(is_allowed_web_origin("https://aistudio.google.com"));
        assert!(is_allowed_web_origin("https://chatgpt.com"));
        assert!(is_allowed_web_origin("https://claude.ai"));
        assert!(is_allowed_web_origin("https://chat.deepseek.com"));
        assert!(is_allowed_web_origin("http://localhost:1420"));
        assert!(!is_allowed_web_origin("https://untrusted.test"));
        assert!(!is_allowed_web_origin(""));

        assert_eq!(
            infer_web_app_key("gemini.google.com", "/StreamGenerate", None),
            "gemini_web"
        );
        assert_eq!(
            infer_web_app_key("chatgpt.com", "/backend-api/conversation", None),
            "chatgpt_web"
        );
        assert_eq!(
            infer_web_app_key("claude.ai", "/api/organizations/1/completion", None),
            "claude_web"
        );
    }

    #[tokio::test]
    async fn forwards_request_and_records_exact_model_and_usage() {
        // 启动一个模拟上游 OpenAI SSE 服务器
        let mock_upstream = Router::new().route(
            "/v1/responses",
            any(|| async {
                let sse = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}\n\n\
                           data: {\"type\":\"response.completed\",\"response\":{\"model\":\"gpt-6.2-astra\",\"usage\":{\"input_tokens\":512,\"output_tokens\":64,\"input_tokens_details\":{\"cached_tokens\":1024}}}}\n\n\
                           data: [DONE]\n\n";
                (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    sse,
                )
            }),
        );
        let upstream_listener = match TcpListener::bind("127.0.0.1:0").await {
            Ok(l) => l,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return,
            Err(e) => panic!("绑定测试上游端口失败: {e}"),
        };
        let upstream_addr = upstream_listener.local_addr().unwrap();
        let upstream_handle = tokio::spawn(async move {
            let _ = axum::serve(upstream_listener, mock_upstream).await;
        });

        // 启动 WorkSinan 流量转发网关
        let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gw_port = gw_listener.local_addr().unwrap().port();
        drop(gw_listener);

        let cfg = GatewayConfig {
            auto_start: false,
            host: "127.0.0.1".to_string(),
            port: gw_port,
            scan_local_sessions: false,
            routes: vec![GatewayRoute {
                app_key: "codex".to_string(),
                app_name: "Codex".to_string(),
                upstream_url: format!("http://{upstream_addr}"),
                provider_name: "Mock 上游".to_string(),
                default_model: None,
                source: "manual".to_string(),
                enabled: true,
                env_var_hint: "OPENAI_BASE_URL".to_string(),
            }],
        };
        let shared = Arc::new(GatewayShared::new(
            Arc::new(RwLock::new(cfg)),
            Arc::new(Mutex::new(GatewayRuntimeState::default())),
        ));
        let status = Arc::new(Mutex::new(GatewayStatusDto::default()));
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
        let (ready_tx, ready_rx) = oneshot::channel();
        let gw_shared = shared.clone();
        let gw_status = status.clone();
        let gw_handle = tokio::spawn(async move {
            serve_with_ready(
                gw_shared,
                gw_status,
                async move {
                    let _ = shutdown_rx.changed().await;
                },
                Some(ready_tx),
            )
            .await;
        });
        ready_rx.await.unwrap();

        // 通过网关发送请求
        let client = reqwest::Client::new();
        let resp = client
            .post(format!(
                "http://127.0.0.1:{gw_port}/proxy/codex/v1/responses"
            ))
            .json(&json!({ "model": "gpt-6.2-astra", "stream": true, "input": "ping" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let text = resp.text().await.unwrap();
        assert!(text.contains("response.completed"));

        // 等待后台日志写入完成
        tokio::time::sleep(Duration::from_millis(60)).await;
        let logs = shared.runtime.lock().unwrap().snapshot_logs();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].app_key, "codex");
        assert_eq!(logs[0].model, "gpt-6.2-astra");
        assert_eq!(logs[0].input_tokens, 512);
        assert_eq!(logs[0].output_tokens, 64);
        assert_eq!(logs[0].cache_read_tokens, 1024);
        assert!(logs[0].response_bytes > 0);
        assert!(logs[0].ttft_ms.is_some());

        let _ = shutdown_tx.send(true);
        let _ = gw_handle.await;
        upstream_handle.abort();
    }
}
