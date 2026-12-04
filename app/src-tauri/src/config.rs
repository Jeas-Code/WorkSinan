use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

fn default_warn() -> f64 {
    0.8
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaRule {
    #[serde(rename = "type")]
    pub quota_type: String,
    #[serde(default)]
    pub max_requests_per_5h: Option<u32>,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    #[serde(default)]
    pub max_requests_per_day: Option<u32>,
    #[serde(default = "default_warn")]
    pub warn_threshold: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDef {
    pub name: String,
    pub mode: String,
    pub executable: String,
    #[serde(default)]
    pub args_template: Vec<String>,
    #[serde(default)]
    pub context_file: Option<String>,
    #[serde(default)]
    pub quota: Option<QuotaRule>,
    #[serde(default)]
    pub mcp_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_interval")]
    pub interval_seconds: u64,
    #[serde(default = "default_concurrency")]
    pub max_concurrency: usize,
}

fn default_enabled() -> bool {
    true
}
fn default_interval() -> u64 {
    60
}
fn default_concurrency() -> usize {
    2
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_seconds: 60,
            max_concurrency: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    #[serde(default = "default_mcp_host")]
    pub host: String,
    #[serde(default = "default_mcp_port")]
    pub port: u16,
}

fn default_mcp_host() -> String {
    "127.0.0.1".to_string()
}
fn default_mcp_port() -> u16 {
    18765
}

impl Default for McpServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 18765,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolsConfig {
    #[serde(default)]
    pub workspace_root: String,
    #[serde(default)]
    pub scheduler: SchedulerConfig,
    #[serde(default)]
    pub mcp_server: McpServerConfig,
    #[serde(default)]
    pub tools: HashMap<String, ToolDef>,
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            workspace_root: String::new(),
            scheduler: SchedulerConfig::default(),
            mcp_server: McpServerConfig::default(),
            tools: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConfigBundle {
    pub workspace_root: PathBuf,
    pub tools: ToolsConfig,
    pub config_path: PathBuf,
    pub raw_yaml: String,
}

pub const WINDOWS_DEFAULT_WORKSPACE: &str = r"C:\Programs\WorkSinan";
pub const LEGACY_WINDOWS_DEFAULT_WORKSPACE: &str = r"C:\Programs\WorkAssistant";

pub fn default_workspace_root() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let current = PathBuf::from(WINDOWS_DEFAULT_WORKSPACE);
        let legacy = PathBuf::from(LEGACY_WINDOWS_DEFAULT_WORKSPACE);
        // 品牌升级后沿用旧工作区，确保已有任务与文档无需迁移
        if !current.exists() && legacy.exists() {
            return legacy;
        }
        current
    }
    #[cfg(not(target_os = "windows"))]
    {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let current = home.join("WorkSinan");
        let legacy = home.join("WorkAssistant");
        // 品牌升级后沿用旧工作区，确保已有任务与文档无需迁移
        if !current.exists() && legacy.exists() {
            return legacy;
        }
        current
    }
}

fn client_config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("WorkSinan")
        .join("client.json")
}

fn legacy_client_config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("WorkAssistant")
        .join("client.json")
}

#[derive(Debug, Serialize, Deserialize)]
struct ClientConfig {
    #[serde(rename = "workspaceRoot")]
    workspace_root: String,
}

fn read_client_workspace(path: &Path) -> Option<PathBuf> {
    let raw = fs::read_to_string(path).ok()?;
    let cfg = serde_json::from_str::<ClientConfig>(&raw).ok()?;
    let trimmed = cfg.workspace_root.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

pub fn load_client_workspace() -> PathBuf {
    let path = client_config_path();
    if let Some(root) = read_client_workspace(&path) {
        return root;
    }
    if let Some(root) = read_client_workspace(&legacy_client_config_path()) {
        // 首次以新品牌启动时，把旧客户端配置迁移到新目录
        let _ = save_client_workspace(&root);
        return root;
    }
    default_workspace_root()
}

pub fn save_client_workspace(root: &Path) -> Result<(), String> {
    let path = client_config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建客户端配置目录失败: {e}"))?;
    }
    let cfg = ClientConfig {
        workspace_root: root.to_string_lossy().to_string(),
    };
    let text = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("写入客户端配置失败: {e}"))
}

fn escape_yaml_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn default_tools_yaml(root: &Path) -> String {
    let root = escape_yaml_string(&root.to_string_lossy());
    format!(
        r#"workspace_root: "{root}"
scheduler:
  enabled: true
  interval_seconds: 60
  max_concurrency: 2
mcp_server:
  host: "127.0.0.1"
  port: 18765
tools:
  codex_cli:
    name: "Codex CLI"
    mode: "cli"
    executable: "codex"
    args_template: ["exec", "--full-auto", "{{prompt}}"]
    context_file: "AGENTS.md"
    quota:
      type: "window_limit"
      max_requests_per_5h: 50
      warn_threshold: 0.8
  claude_cli:
    name: "Claude Code"
    mode: "cli"
    executable: "claude"
    args_template: ["-p", "{{prompt}}", "--output-format", "stream-json"]
    context_file: "CLAUDE.md"
    quota:
      type: "token_billing"
      monthly_budget_usd: 100.0
      warn_threshold: 0.85
  antigravity_cli:
    name: "Antigravity CLI"
    mode: "cli"
    executable: "agy"
    args_template: ["run", "--prompt", "{{prompt}}"]
    context_file: "GEMINI.md"
    quota:
      type: "daily_limit"
      max_requests_per_day: 200
      warn_threshold: 0.8
  antigravity_desktop:
    name: "Antigravity IDE"
    mode: "desktop"
    executable: "antigravity"
    args_template: ["{{output_dir}}"]
    context_file: "GEMINI.md"
    mcp_enabled: true
  claude_desktop:
    name: "Claude Desktop"
    mode: "desktop"
    executable: "claude-desktop"
    args_template: []
    context_file: "CLAUDE.md"
    mcp_enabled: true
  workbuddy_desktop:
    name: "WorkBuddy"
    mode: "desktop"
    executable: "workbuddy"
    args_template: []
    context_file: "AGENTS.md"
    mcp_enabled: true
  trae_cn_desktop:
    name: "TRAE CN"
    mode: "desktop"
    executable: "trae-cn"
    args_template: ["{{output_dir}}"]
    context_file: "AGENTS.md"
    mcp_enabled: true
  builtin_test:
    name: "内置链路测试 (Node)"
    mode: "cli"
    executable: "node"
    args_template: ["{{workspace_root}}/config/test_agent.js", "{{output_dir}}"]
    context_file: "AGENTS.md"
    quota:
      type: "daily_limit"
      max_requests_per_day: 100
      warn_threshold: 0.8
"#
    )
}

pub fn ensure_layout(root: &Path) -> Result<(), String> {
    let dirs = [
        "data/knowledge",
        "data/meetings",
        "data/tasks",
        "outputs",
        "config",
        "logs",
    ];
    for d in dirs {
        fs::create_dir_all(root.join(d)).map_err(|e| format!("创建目录 {d} 失败: {e}"))?;
    }
    let tools_path = root.join("config").join("tools.yaml");
    if !tools_path.exists() {
        fs::write(&tools_path, default_tools_yaml(root))
            .map_err(|e| format!("写入 tools.yaml 失败: {e}"))?;
    }
    Ok(())
}

pub fn load_config(root: &Path) -> Result<ConfigBundle, String> {
    ensure_layout(root)?;
    let config_path = root.join("config").join("tools.yaml");
    let raw_yaml =
        fs::read_to_string(&config_path).map_err(|e| format!("读取 tools.yaml 失败: {e}"))?;
    let tools: ToolsConfig =
        serde_yaml::from_str(&raw_yaml).map_err(|e| format!("解析 tools.yaml 失败: {e}"))?;
    Ok(ConfigBundle {
        workspace_root: root.to_path_buf(),
        tools,
        config_path,
        raw_yaml,
    })
}

pub fn save_tools_yaml(root: &Path, text: &str) -> Result<ConfigBundle, String> {
    let parsed: ToolsConfig =
        serde_yaml::from_str(text).map_err(|e| format!("YAML 语法错误: {e}"))?;
    let declared = parsed.workspace_root.trim();
    if !declared.is_empty() && Path::new(declared) != root {
        return Err(
            "workspace_root 与当前工作区不一致，请使用设置页的「切换工作区」功能修改".to_string(),
        );
    }
    let config_path = root.join("config").join("tools.yaml");
    fs::write(&config_path, text).map_err(|e| format!("写入 tools.yaml 失败: {e}"))?;
    load_config(root)
}

pub fn update_scheduler(
    root: &Path,
    enabled: bool,
    interval_seconds: u64,
    max_concurrency: usize,
) -> Result<ConfigBundle, String> {
    let interval = interval_seconds.max(10);
    let concurrency = max_concurrency.max(1);
    let path = root.join("config").join("tools.yaml");
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取 tools.yaml 失败: {e}"))?;
    let mut value: serde_yaml::Value =
        serde_yaml::from_str(&raw).map_err(|e| format!("解析 tools.yaml 失败: {e}"))?;
    if let serde_yaml::Value::Mapping(map) = &mut value {
        let mut sc = serde_yaml::Mapping::new();
        sc.insert(
            serde_yaml::Value::String("enabled".into()),
            serde_yaml::Value::Bool(enabled),
        );
        sc.insert(
            serde_yaml::Value::String("interval_seconds".into()),
            serde_yaml::Value::Number(serde_yaml::Number::from(interval)),
        );
        sc.insert(
            serde_yaml::Value::String("max_concurrency".into()),
            serde_yaml::Value::Number(serde_yaml::Number::from(concurrency)),
        );
        map.insert(
            serde_yaml::Value::String("scheduler".into()),
            serde_yaml::Value::Mapping(sc),
        );
    }
    let text = serde_yaml::to_string(&value).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("写入 tools.yaml 失败: {e}"))?;
    load_config(root)
}

pub fn sanitize_mcp_host(host: &str) -> String {
    let h = host.trim();
    let lower = h.to_ascii_lowercase();
    // 仅允许本地环回地址，任何通配/局域网地址都回退到 127.0.0.1
    if lower == "localhost" || lower == "::1" || lower == "[::1]" {
        return "127.0.0.1".to_string();
    }
    if lower == "127.0.0.1" || lower.starts_with("127.") {
        return h.to_string();
    }
    "127.0.0.1".to_string()
}

/// 常用工具的展示顺序，未列出的按名称排序追加
pub fn ordered_tool_keys(tools: &HashMap<String, ToolDef>) -> Vec<String> {
    const PREFERRED: [&str; 8] = [
        "codex_cli",
        "claude_cli",
        "antigravity_cli",
        "antigravity_desktop",
        "claude_desktop",
        "workbuddy_desktop",
        "trae_cn_desktop",
        "builtin_test",
    ];
    let mut keys: Vec<String> = Vec::new();
    for k in PREFERRED {
        if tools.contains_key(k) {
            keys.push(k.to_string());
        }
    }
    let mut rest: Vec<String> = tools
        .keys()
        .filter(|k| !PREFERRED.contains(&k.as_str()))
        .cloned()
        .collect();
    rest.sort();
    keys.extend(rest);
    keys
}
