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

/// 内置云端大模型直跑虚拟工具标识（无需在 tools.yaml 中手写）
pub const CLOUD_LLM_TOOL_KEY: &str = "cloud_llm";
/// 桌面端自动粘贴默认等待时长（毫秒）
pub const DEFAULT_AUTO_PASTE_DELAY_MS: u64 = 1800;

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
    /// 桌面客户端唤起后是否自动激活窗口并模拟粘贴（Cmd+V / Ctrl+V）
    #[serde(default)]
    pub auto_paste: bool,
    /// 自动粘贴后是否自动按回车发送（默认关闭，需显式开启）
    #[serde(default)]
    pub auto_submit: bool,
    /// 唤起桌面客户端后等待窗口就绪再粘贴的延迟（毫秒，默认 1800）
    #[serde(default)]
    pub auto_paste_delay_ms: Option<u64>,
    /// 对支持 MCP 的桌面工具，剪贴板仅写入精简 MCP 领取口令而非完整长 Prompt
    #[serde(default)]
    pub mcp_short_prompt: bool,
    /// 用量输出格式：json（仅结构化 JSON）/ text（仅文本正则）；留空表示自动识别
    #[serde(default)]
    pub usage_format: Option<String>,
    /// 多轮输出的用量聚合方式：last（取最后一条累计值，默认）/ sum（逐条累加）
    #[serde(default)]
    pub usage_aggregate: Option<String>,
    /// 额度超限时自动降级切换的备用 CLI 工具 key 列表（按顺序尝试）
    #[serde(default)]
    pub fallback_tools: Vec<String>,
    /// 单工具级 CLI 执行超时（秒），为空时使用 scheduler.default_timeout_seconds
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_interval")]
    pub interval_seconds: u64,
    #[serde(default = "default_concurrency")]
    pub max_concurrency: usize,
    /// 派发前通过 FTS5 自动召回相关知识/会议文档的条数（0 表示关闭）
    #[serde(default = "default_auto_context_limit")]
    pub auto_context_limit: usize,
    /// CLI 任务默认执行超时（秒，默认 1800 = 30 分钟，0 表示不限）
    #[serde(default = "default_timeout_seconds")]
    pub default_timeout_seconds: u64,
    /// 会议目录落盘新纪要时是否自动提取 `- [ ]` 待办并创建任务
    #[serde(default)]
    pub auto_extract_meeting_todos: bool,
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
fn default_auto_context_limit() -> usize {
    3
}
fn default_timeout_seconds() -> u64 {
    1800
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_seconds: 60,
            max_concurrency: 2,
            auto_context_limit: default_auto_context_limit(),
            default_timeout_seconds: default_timeout_seconds(),
            auto_extract_meeting_todos: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    #[serde(default = "default_mcp_host")]
    pub host: String,
    #[serde(default = "default_mcp_port")]
    pub port: u16,
    /// Webhook 自动建单接口的鉴权 Token（留空表示默认关闭 Webhook 入口）。
    /// 配置公网回调地址后，该 Token 也用于保护同端口的 MCP 请求。
    #[serde(default)]
    pub webhook_token: Option<String>,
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
            webhook_token: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImPushConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_im_provider")]
    pub provider: String,
    #[serde(default)]
    pub webhook_url: String,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub public_callback_url: Option<String>,
    #[serde(default)]
    pub feishu_verification_token: Option<String>,
    #[serde(default)]
    pub feishu_encrypt_key: Option<String>,
    #[serde(default = "default_enabled")]
    pub notify_on_clarification: bool,
    #[serde(default = "default_enabled")]
    pub notify_on_waiting_review: bool,
    #[serde(default)]
    pub notify_on_failed: bool,
}

fn default_im_provider() -> String {
    "feishu".to_string()
}

impl Default for ImPushConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: default_im_provider(),
            webhook_url: String::new(),
            secret: None,
            public_callback_url: None,
            feishu_verification_token: None,
            feishu_encrypt_key: None,
            notify_on_clarification: true,
            notify_on_waiting_review: true,
            notify_on_failed: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickCaptureConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_quick_capture_shortcut")]
    pub shortcut: String,
    #[serde(default)]
    pub default_tool: Option<String>,
    #[serde(default)]
    pub hide_on_blur: bool,
}

fn default_quick_capture_shortcut() -> String {
    "CommandOrControl+Shift+Space".to_string()
}

impl Default for QuickCaptureConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            shortcut: default_quick_capture_shortcut(),
            default_tool: None,
            hide_on_blur: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterConfig {
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub pubkey: Option<String>,
    #[serde(default)]
    pub auto_check: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebToolsConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// 搜索引擎提供方：tavily | brave | serper | searxng
    #[serde(default = "default_search_provider")]
    pub search_provider: String,
    /// 读取搜索 API Key 的环境变量名（例如 TAVILY_API_KEY / BRAVE_API_KEY / SERPER_API_KEY）
    #[serde(default = "default_search_api_key_env")]
    pub search_api_key_env: String,
    /// 可选：直接配置 API Key（建议优先使用 search_api_key_env 环境变量）
    #[serde(default)]
    pub search_api_key: Option<String>,
    /// 搜索 API 端点地址（可在 tools.yaml 中配置对应搜索服务接口或代理地址）
    #[serde(default)]
    pub search_endpoint: Option<String>,
    /// 可选：自建 SearXNG 实例地址
    #[serde(default)]
    pub searxng_base_url: Option<String>,
    /// 网页抓取超时（秒，默认 15，范围 3~60）
    #[serde(default = "default_fetch_timeout_seconds")]
    pub fetch_timeout_seconds: u64,
    /// 可选：域名白名单（留空不限公网域名，始终拦截私网与回环 IP）
    #[serde(default)]
    pub allowed_domains: Vec<String>,
}

fn default_search_provider() -> String {
    "tavily".to_string()
}
fn default_search_api_key_env() -> String {
    "TAVILY_API_KEY".to_string()
}
fn default_fetch_timeout_seconds() -> u64 {
    15
}

impl Default for WebToolsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            search_provider: default_search_provider(),
            search_api_key_env: default_search_api_key_env(),
            search_api_key: None,
            search_endpoint: None,
            searxng_base_url: None,
            fetch_timeout_seconds: default_fetch_timeout_seconds(),
            allowed_domains: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalMcpServerConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// 传输方式：http（Streamable HTTP）或 stdio（本地子进程）
    #[serde(default = "default_external_mcp_transport")]
    pub transport: String,
    /// http 模式的远程 MCP 端点 URL
    #[serde(default)]
    pub url: Option<String>,
    /// http 模式的附加请求头（支持 ${ENV_VAR} 环境变量替换）
    #[serde(default)]
    pub headers: HashMap<String, String>,
    /// stdio 模式的可执行命令（如 npx / uvx / python / node）
    #[serde(default)]
    pub command: Option<String>,
    /// stdio 模式的命令行参数
    #[serde(default)]
    pub args: Vec<String>,
    /// stdio 模式的附加环境变量（支持 ${ENV_VAR} 环境变量替换）
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// 可选：stdio 模式工作目录
    #[serde(default)]
    pub cwd: Option<String>,
    /// 单次调用超时（秒，默认 60，范围 5~600）
    #[serde(default = "default_external_mcp_timeout")]
    pub timeout_seconds: u64,
    /// 是否允许 readonly 权限数字员工调用此 Server 的工具
    #[serde(default)]
    pub readonly_safe: bool,
}

fn default_external_mcp_transport() -> String {
    "http".to_string()
}
fn default_external_mcp_timeout() -> u64 {
    60
}

impl Default for ExternalMcpServerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            transport: default_external_mcp_transport(),
            url: None,
            headers: HashMap::new(),
            command: None,
            args: Vec::new(),
            env: HashMap::new(),
            cwd: None,
            timeout_seconds: default_external_mcp_timeout(),
            readonly_safe: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ToolsConfig {
    #[serde(default)]
    pub workspace_root: String,
    #[serde(default)]
    pub scheduler: SchedulerConfig,
    #[serde(default)]
    pub mcp_server: McpServerConfig,
    #[serde(default)]
    pub web_tools: WebToolsConfig,
    #[serde(default)]
    pub external_mcp_servers: HashMap<String, ExternalMcpServerConfig>,
    #[serde(default)]
    pub im_push: ImPushConfig,
    #[serde(default)]
    pub quick_capture: QuickCaptureConfig,
    #[serde(default)]
    pub updater: UpdaterConfig,
    #[serde(default)]
    pub tools: HashMap<String, ToolDef>,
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

/// 新安装默认使用用户目录，避免安装包写入 Program Files 时无权限；
/// 已有数据的老路径（含旧版品牌目录）会被自动沿用。
pub fn default_workspace_root() -> PathBuf {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let default_home = home.join("WorkSinan");
    if default_home.exists() {
        return default_home;
    }
    let mut legacy_candidates = vec![home.join("WorkAssistant")];
    if cfg!(target_os = "windows") {
        legacy_candidates.push(PathBuf::from(WINDOWS_DEFAULT_WORKSPACE));
        legacy_candidates.push(PathBuf::from(LEGACY_WINDOWS_DEFAULT_WORKSPACE));
    }
    for candidate in legacy_candidates {
        if candidate.exists() {
            return candidate;
        }
    }
    default_home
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

#[cfg(test)]
#[test]
fn cli_defaults_use_native_model_settings() {
    let defaults = default_tools_yaml(Path::new("workspace"));
    for yaml in [
        defaults.as_str(),
        include_str!("../../../config/tools.example.yaml"),
        include_str!("../../../config/tools.macos.example.yaml"),
    ] {
        let config: ToolsConfig = serde_yaml::from_str(yaml).unwrap();
        for (key, tool) in config.tools.iter().filter(|(_, tool)| tool.mode == "cli") {
            assert!(
                !tool.args_template.iter().any(|arg| {
                    matches!(arg.as_str(), "--model" | "-m") || arg.starts_with("--model=")
                }),
                "{key} overrides the CLI model"
            );
        }
    }
}

pub fn default_tools_yaml(root: &Path) -> String {
    let root = escape_yaml_string(&root.to_string_lossy());
    format!(
        r#"workspace_root: "{root}"
scheduler:
  enabled: true
  interval_seconds: 60
  max_concurrency: 2
  auto_context_limit: 3
  default_timeout_seconds: 1800
  auto_extract_meeting_todos: false
mcp_server:
  host: "127.0.0.1"
  port: 18765
tools:
  codex_cli:
    name: "Codex CLI"
    mode: "cli"
    executable: "codex"
    # --dangerously-bypass-approvals-and-sandbox 会同时跳过审批确认与沙箱限制（支持后台非交互执行与 MCP 调用），
    # 只在信任任务来源时使用；需要收紧时换成 -s workspace-write。
    args_template: ["exec", "--skip-git-repo-check", "--dangerously-bypass-approvals-and-sandbox", "--json", "--add-dir", "{{output_dir}}", "--add-dir", "{{workspace_root}}/data", "{{prompt}}"]
    context_file: "AGENTS.md"
    usage_format: "json"
    usage_aggregate: "sum"
    fallback_tools: ["claude_cli", "antigravity_cli"]
    quota:
      type: "window_limit"
      max_requests_per_5h: 50
      warn_threshold: 0.8
  claude_cli:
    name: "Claude Code"
    mode: "cli"
    executable: "claude"
    # 非交互后台模式（-p）无法弹窗审批工具调用，默认跳过权限确认；如需收紧可换为 --allowedTools。
    # 默认沿用本机 Claude Code 自身模型配置；若接入第三方网关（如 CC Switch）需指定模型，可在此追加 "--model", "<模型名>"。
    args_template: ["-p", "{{prompt}}", "--verbose", "--output-format", "stream-json", "--dangerously-skip-permissions", "--add-dir", "{{output_dir}}", "--add-dir", "{{workspace_root}}/data"]
    context_file: "CLAUDE.md"
    usage_format: "json"
    usage_aggregate: "last"
    fallback_tools: ["codex_cli", "antigravity_cli"]
    quota:
      type: "token_billing"
      monthly_budget_usd: 100.0
      warn_threshold: 0.85
  antigravity_cli:
    name: "Antigravity CLI"
    mode: "cli"
    executable: "agy"
    # 由 agy 自行读取本机模型配置，桌面端当前选择可能与 CLI 不同。
    args_template: ["--output-format", "stream-json", "--dangerously-skip-permissions", "--add-dir", "{{output_dir}}", "--add-dir", "{{workspace_root}}/data", "-p", "{{prompt}}"]
    context_file: "GEMINI.md"
    usage_format: "json"
    fallback_tools: ["codex_cli", "claude_cli"]
    quota:
      type: "daily_limit"
      max_requests_per_day: 200
      warn_threshold: 0.8
  codex_desktop:
    name: "Codex Desktop"
    mode: "desktop"
    executable: "codex"
    args_template: ["app", "{{work_dir}}"]
    context_file: "AGENTS.md"
    mcp_enabled: true
    auto_paste: true
  antigravity_desktop:
    name: "Antigravity IDE"
    mode: "desktop"
    executable: "antigravity"
    args_template: ["{{work_dir}}"]
    context_file: "GEMINI.md"
    mcp_enabled: true
    auto_paste: true
  claude_desktop:
    name: "Claude Desktop"
    mode: "desktop"
    executable: "claude-desktop"
    args_template: []
    context_file: "CLAUDE.md"
    mcp_enabled: true
    auto_paste: true
  gemini_desktop:
    name: "Gemini Desktop"
    mode: "desktop"
    executable: "gemini-desktop"
    args_template: []
    context_file: "GEMINI.md"
    mcp_enabled: true
    auto_paste: true
  workbuddy_desktop:
    name: "WorkBuddy"
    mode: "desktop"
    executable: "workbuddy"
    args_template: []
    context_file: "AGENTS.md"
    mcp_enabled: true
    auto_paste: true
  trae_cn_desktop:
    name: "TRAE CN"
    mode: "desktop"
    executable: "trae-cn"
    args_template: ["{{work_dir}}"]
    context_file: "AGENTS.md"
    mcp_enabled: true
    auto_paste: true
  cursor_desktop:
    name: "Cursor"
    mode: "desktop"
    executable: "cursor"
    args_template: ["{{work_dir}}"]
    context_file: "AGENTS.md"
    mcp_enabled: true
    auto_paste: true
"#
    )
}

pub fn ensure_layout(root: &Path) -> Result<(), String> {
    let dirs = [
        "data/knowledge",
        "data/meetings",
        "data/tasks",
        "data/attachments",
        "data/memories",
        "outputs",
        "config",
        "logs",
        "trash",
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

const VALID_PLACEHOLDERS: [&str; 7] = [
    "{prompt}",
    "{output_dir}",
    "{workspace_root}",
    "{context_file}",
    "{task_id}",
    "{title}",
    "{work_dir}",
];

/// 保存前做字段级校验，所有错误一次性汇总返回，错误信息带字段路径
pub fn validate_tools_config(cfg: &ToolsConfig) -> Result<(), String> {
    let mut errors: Vec<String> = Vec::new();

    if cfg.tools.is_empty() {
        errors.push("tools: 至少需要配置一个 AI 工具".to_string());
    }
    if cfg.scheduler.interval_seconds < 10 {
        errors.push("scheduler.interval_seconds: 不能小于 10".to_string());
    }
    if cfg.scheduler.max_concurrency == 0 || cfg.scheduler.max_concurrency > 16 {
        errors.push("scheduler.max_concurrency: 必须在 1 到 16 之间".to_string());
    }
    if cfg.mcp_server.port < 1024 {
        errors.push("mcp_server.port: 必须大于等于 1024".to_string());
    }

    for (key, tool) in &cfg.tools {
        let path = format!("tools.{key}");
        if !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            errors.push(format!("{path}: 键名只能包含字母、数字、下划线和连字符"));
        }
        if tool.name.trim().is_empty() {
            errors.push(format!("{path}.name: 不能为空"));
        }
        if !matches!(tool.mode.as_str(), "cli" | "desktop") {
            errors.push(format!(
                "{path}.mode: 必须是 cli 或 desktop，当前为 {}",
                tool.mode
            ));
        }
        if tool.executable.trim().is_empty() {
            errors.push(format!("{path}.executable: 不能为空"));
        }
        if let Some(fmt) = tool.usage_format.as_deref() {
            if !matches!(fmt, "json" | "text" | "auto") {
                errors.push(format!(
                    "{path}.usage_format: 可选 json / text / auto，当前为 {fmt}"
                ));
            }
        }
        if let Some(agg) = tool.usage_aggregate.as_deref() {
            if !matches!(agg, "last" | "sum") {
                errors.push(format!(
                    "{path}.usage_aggregate: 可选 last / sum，当前为 {agg}"
                ));
            }
        }
        if let Some(ctx) = tool.context_file.as_deref() {
            if ctx.trim().is_empty()
                || ctx.contains('/')
                || ctx.contains('\\')
                || ctx.contains("..")
            {
                errors.push(format!(
                    "{path}.context_file: 只能填写产物目录内的文件名，例如 AGENTS.md"
                ));
            }
        }
        for (index, fb) in tool.fallback_tools.iter().enumerate() {
            if fb == key {
                errors.push(format!(
                    "{path}.fallback_tools[{index}]: 不能将工具自身配置为降级目标"
                ));
            } else if !cfg.tools.contains_key(fb) {
                errors.push(format!(
                    "{path}.fallback_tools[{index}]: 降级工具 {fb} 不存在"
                ));
            }
        }
        if let Some(timeout) = tool.timeout_seconds {
            if (1..30).contains(&timeout) {
                errors.push(format!(
                    "{path}.timeout_seconds: 超时时间不能小于 30 秒（0 表示不限）"
                ));
            }
        }
        if let Some(delay) = tool.auto_paste_delay_ms {
            if !(300..=15_000).contains(&delay) {
                errors.push(format!(
                    "{path}.auto_paste_delay_ms: 自动粘贴延迟必须在 300 到 15000 毫秒之间"
                ));
            }
        }
        for (index, arg) in tool.args_template.iter().enumerate() {
            let mut rest = arg.as_str();
            while let Some(start) = rest.find('{') {
                match rest[start..].find('}') {
                    Some(offset) => {
                        let token = &rest[start..=start + offset];
                        if !VALID_PLACEHOLDERS.contains(&token) {
                            errors.push(format!(
                                "{path}.args_template[{index}]: 未知占位符 {token}，可用占位符为 {}",
                                VALID_PLACEHOLDERS.join(" ")
                            ));
                        }
                        rest = &rest[start + offset + 1..];
                    }
                    None => {
                        errors.push(format!("{path}.args_template[{index}]: 存在未闭合的占位符"));
                        break;
                    }
                }
            }
        }
        if let Some(quota) = &tool.quota {
            match quota.quota_type.as_str() {
                "window_limit" => {
                    if quota.max_requests_per_5h.unwrap_or(0) == 0 {
                        errors.push(format!(
                            "{path}.quota.max_requests_per_5h: window_limit 必须配置大于 0 的上限"
                        ));
                    }
                }
                "daily_limit" => {
                    if quota.max_requests_per_day.unwrap_or(0) == 0 {
                        errors.push(format!(
                            "{path}.quota.max_requests_per_day: daily_limit 必须配置大于 0 的上限"
                        ));
                    }
                }
                "token_billing" => {
                    if quota.monthly_budget_usd.unwrap_or(0.0) <= 0.0 {
                        errors.push(format!(
                            "{path}.quota.monthly_budget_usd: token_billing 必须配置大于 0 的预算"
                        ));
                    }
                }
                other => errors.push(format!(
                    "{path}.quota.type: 不支持的类型 {other}，可选 window_limit / daily_limit / token_billing"
                )),
            }
            if quota.warn_threshold <= 0.0 || quota.warn_threshold > 1.0 {
                errors.push(format!(
                    "{path}.quota.warn_threshold: 必须在 0 到 1 之间（例如 0.8）"
                ));
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "tools.yaml 校验未通过：\n- {}",
            errors.join("\n- ")
        ))
    }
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
    validate_tools_config(&parsed)?;
    let config_path = root.join("config").join("tools.yaml");
    fs::write(&config_path, text).map_err(|e| format!("写入 tools.yaml 失败: {e}"))?;
    load_config(root)
}

pub fn update_scheduler(
    root: &Path,
    enabled: bool,
    interval_seconds: u64,
    max_concurrency: usize,
    auto_context_limit: Option<usize>,
    default_timeout_seconds: Option<u64>,
    auto_extract_meeting_todos: Option<bool>,
) -> Result<ConfigBundle, String> {
    let interval = interval_seconds.max(10);
    let concurrency = max_concurrency.max(1);
    let path = root.join("config").join("tools.yaml");
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取 tools.yaml 失败: {e}"))?;
    let mut value: serde_yaml::Value =
        serde_yaml::from_str(&raw).map_err(|e| format!("解析 tools.yaml 失败: {e}"))?;
    if let serde_yaml::Value::Mapping(map) = &mut value {
        let key = serde_yaml::Value::String("scheduler".into());
        let mut sc = match map.get(&key) {
            Some(serde_yaml::Value::Mapping(existing)) => existing.clone(),
            _ => serde_yaml::Mapping::new(),
        };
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
        if let Some(limit) = auto_context_limit {
            sc.insert(
                serde_yaml::Value::String("auto_context_limit".into()),
                serde_yaml::Value::Number(serde_yaml::Number::from(limit.min(10))),
            );
        }
        if let Some(timeout) = default_timeout_seconds {
            sc.insert(
                serde_yaml::Value::String("default_timeout_seconds".into()),
                serde_yaml::Value::Number(serde_yaml::Number::from(timeout)),
            );
        }
        if let Some(extract) = auto_extract_meeting_todos {
            sc.insert(
                serde_yaml::Value::String("auto_extract_meeting_todos".into()),
                serde_yaml::Value::Bool(extract),
            );
        }
        map.insert(key, serde_yaml::Value::Mapping(sc));
    }
    let text = serde_yaml::to_string(&value).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("写入 tools.yaml 失败: {e}"))?;
    load_config(root)
}

/// 更新指定桌面 AI 工具的自动粘贴与 MCP 精简口令配置并写回 tools.yaml
pub fn update_desktop_tool_automation(
    root: &Path,
    tool_key: &str,
    auto_paste: bool,
    auto_submit: bool,
    auto_paste_delay_ms: u64,
    mcp_short_prompt: bool,
) -> Result<ConfigBundle, String> {
    let delay = auto_paste_delay_ms.clamp(300, 15_000);
    let path = root.join("config").join("tools.yaml");
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取 tools.yaml 失败: {e}"))?;
    let mut value: serde_yaml::Value =
        serde_yaml::from_str(&raw).map_err(|e| format!("解析 tools.yaml 失败: {e}"))?;
    let tools_key = serde_yaml::Value::String("tools".into());
    let target_key = serde_yaml::Value::String(tool_key.trim().into());
    let updated = if let serde_yaml::Value::Mapping(map) = &mut value {
        if let Some(serde_yaml::Value::Mapping(tools_map)) = map.get_mut(&tools_key) {
            if let Some(serde_yaml::Value::Mapping(tool_map)) = tools_map.get_mut(&target_key) {
                tool_map.insert(
                    serde_yaml::Value::String("auto_paste".into()),
                    serde_yaml::Value::Bool(auto_paste),
                );
                tool_map.insert(
                    serde_yaml::Value::String("auto_submit".into()),
                    serde_yaml::Value::Bool(auto_submit),
                );
                tool_map.insert(
                    serde_yaml::Value::String("auto_paste_delay_ms".into()),
                    serde_yaml::Value::Number(serde_yaml::Number::from(delay)),
                );
                tool_map.insert(
                    serde_yaml::Value::String("mcp_short_prompt".into()),
                    serde_yaml::Value::Bool(mcp_short_prompt),
                );
                true
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };
    if !updated {
        return Err(format!("工具配置不存在: {tool_key}"));
    }
    let text = serde_yaml::to_string(&value).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("写入 tools.yaml 失败: {e}"))?;
    load_config(root)
}

/// 更新或清空 mcp_server.webhook_token 并写回 tools.yaml
pub fn update_webhook_token(root: &Path, token: Option<&str>) -> Result<ConfigBundle, String> {
    let path = root.join("config").join("tools.yaml");
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取 tools.yaml 失败: {e}"))?;
    let mut value: serde_yaml::Value =
        serde_yaml::from_str(&raw).map_err(|e| format!("解析 tools.yaml 失败: {e}"))?;
    if let serde_yaml::Value::Mapping(map) = &mut value {
        let key = serde_yaml::Value::String("mcp_server".into());
        let mut mcp = match map.get(&key) {
            Some(serde_yaml::Value::Mapping(existing)) => existing.clone(),
            _ => serde_yaml::Mapping::new(),
        };
        let token_key = serde_yaml::Value::String("webhook_token".into());
        match token.map(str::trim).filter(|s| !s.is_empty()) {
            Some(t) => {
                mcp.insert(token_key, serde_yaml::Value::String(t.to_string()));
            }
            None => {
                mcp.remove(&token_key);
            }
        }
        map.insert(key, serde_yaml::Value::Mapping(mcp));
    }
    let text = serde_yaml::to_string(&value).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("写入 tools.yaml 失败: {e}"))?;
    load_config(root)
}

/// 更新外部 IM 双向触达配置（飞书 / 企微 / 钉钉）并写回 tools.yaml
pub fn update_im_push(root: &Path, im: &ImPushConfig) -> Result<ConfigBundle, String> {
    let path = root.join("config").join("tools.yaml");
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取 tools.yaml 失败: {e}"))?;
    let mut value: serde_yaml::Value =
        serde_yaml::from_str(&raw).map_err(|e| format!("解析 tools.yaml 失败: {e}"))?;
    if let serde_yaml::Value::Mapping(map) = &mut value {
        let key = serde_yaml::Value::String("im_push".into());
        let serialized = serde_yaml::to_value(im).map_err(|e| e.to_string())?;
        map.insert(key, serialized);
    }
    let text = serde_yaml::to_string(&value).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("写入 tools.yaml 失败: {e}"))?;
    load_config(root)
}

pub fn save_tools_config(root: &Path, tools: &ToolsConfig) -> Result<(), String> {
    let path = root.join("config").join("tools.yaml");
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取 tools.yaml 失败: {e}"))?;
    let mut value: serde_yaml::Value =
        serde_yaml::from_str(&raw).map_err(|e| format!("解析 tools.yaml 失败: {e}"))?;
    if let serde_yaml::Value::Mapping(map) = &mut value {
        map.insert(
            serde_yaml::Value::String("im_push".into()),
            serde_yaml::to_value(&tools.im_push).map_err(|e| e.to_string())?,
        );
        map.insert(
            serde_yaml::Value::String("quick_capture".into()),
            serde_yaml::to_value(&tools.quick_capture).map_err(|e| e.to_string())?,
        );
        map.insert(
            serde_yaml::Value::String("updater".into()),
            serde_yaml::to_value(&tools.updater).map_err(|e| e.to_string())?,
        );
    }
    let text = serde_yaml::to_string(&value).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("写入 tools.yaml 失败: {e}"))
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
    const PREFERRED: [&str; 10] = [
        "codex_cli",
        "claude_cli",
        "antigravity_cli",
        "codex_desktop",
        "antigravity_desktop",
        "claude_desktop",
        "gemini_desktop",
        "workbuddy_desktop",
        "trae_cn_desktop",
        "cursor_desktop",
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
