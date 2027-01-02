use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// 云端模型调用分层档位：按任务复杂度自动选择快/省、标准、强推理或视觉模型，未配置时回退默认模型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelTier {
    Fast,
    Standard,
    Reasoning,
    Vision,
}

impl ModelTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Standard => "standard",
            Self::Reasoning => "reasoning",
            Self::Vision => "vision",
        }
    }
}

/// 本地私有存储的云端 OpenAI 兼容模型配置（保存在 `<workspace>/config/cloud_llm.json`）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudLlmConfig {
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    /// 可选：向量模型名称（如 text-embedding-v3 / text-embedding-3-small），配置后启用混合语义检索
    #[serde(default)]
    pub embedding_model: String,
    /// 可选：快/省模型（摘要、分类、SOP 提炼、Light 档任务）
    #[serde(default)]
    pub fast_model: String,
    /// 可选：强推理模型（深度复盘、架构评审、里程碑终审、Deep 档任务）
    #[serde(default)]
    pub reasoning_model: String,
    /// 可选：多模态视觉模型（带图片附件或 OCR 任务）
    #[serde(default)]
    pub vision_model: String,
}

/// 返回给前端的脱敏配置视图：绝不回传明文 API Key
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudLlmPublicDto {
    pub base_url: String,
    pub model: String,
    pub has_api_key: bool,
    pub embedding_model: String,
    pub fast_model: String,
    pub reasoning_model: String,
    pub vision_model: String,
    pub configured: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SaveCloudLlmInput {
    pub base_url: String,
    pub model: String,
    /// 留空表示保留已配置的访问密钥；传入新值则更新
    pub api_key: Option<String>,
    pub clear_api_key: Option<bool>,
    pub embedding_model: Option<String>,
    pub fast_model: Option<String>,
    pub reasoning_model: Option<String>,
    pub vision_model: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudLlmTestResult {
    pub ok: bool,
    pub latency_ms: u128,
    pub reply: String,
    pub model: String,
}

#[derive(Debug, Clone)]
pub struct ChatJsonResult {
    pub value: Value,
    pub total_tokens: i64,
    pub raw_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAiToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone)]
pub struct ChatStepResult {
    pub content: String,
    pub tool_calls: Vec<OpenAiToolCall>,
    pub assistant_message: Value,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub total_tokens: i64,
    pub cached_tokens: i64,
}

impl CloudLlmConfig {
    pub fn is_chat_ready(&self) -> bool {
        !self.base_url.trim().is_empty()
            && !self.model.trim().is_empty()
            && !self.api_key.trim().is_empty()
    }

    pub fn is_embedding_ready(&self) -> bool {
        !self.base_url.trim().is_empty()
            && !self.embedding_model.trim().is_empty()
            && !self.api_key.trim().is_empty()
    }

    /// 按分层档位解析最终模型名称；未单独配置时自动回退默认主模型。
    pub fn model_for_tier(&self, tier: ModelTier) -> &str {
        let candidate = match tier {
            ModelTier::Fast => self.fast_model.trim(),
            ModelTier::Standard => self.model.trim(),
            ModelTier::Reasoning => self.reasoning_model.trim(),
            ModelTier::Vision => self.vision_model.trim(),
        };
        if !candidate.is_empty() {
            candidate
        } else {
            self.model.trim()
        }
    }

    pub fn to_public_dto(&self) -> CloudLlmPublicDto {
        CloudLlmPublicDto {
            base_url: self.base_url.clone(),
            model: self.model.clone(),
            has_api_key: !self.api_key.trim().is_empty(),
            embedding_model: self.embedding_model.clone(),
            fast_model: self.fast_model.clone(),
            reasoning_model: self.reasoning_model.clone(),
            vision_model: self.vision_model.clone(),
            configured: self.is_chat_ready(),
        }
    }
}

pub fn config_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join("config").join("cloud_llm.json")
}

pub fn load_config(workspace_root: &Path) -> CloudLlmConfig {
    let path = config_path(workspace_root);
    let Ok(raw) = fs::read_to_string(path) else {
        return CloudLlmConfig::default();
    };
    serde_json::from_str::<CloudLlmConfig>(&raw).unwrap_or_default()
}

pub fn save_config(
    workspace_root: &Path,
    input: SaveCloudLlmInput,
) -> Result<CloudLlmPublicDto, String> {
    let mut current = load_config(workspace_root);
    let base_url = input.base_url.trim().trim_end_matches('/').to_string();
    if !base_url.is_empty() && !base_url.starts_with("https://") && !base_url.starts_with("http://")
    {
        return Err("服务地址必须以 https:// 或 http:// 开头".to_string());
    }
    current.base_url = base_url;
    current.model = input.model.trim().to_string();
    current.embedding_model = input.embedding_model.unwrap_or_default().trim().to_string();
    if let Some(m) = input.fast_model {
        current.fast_model = m.trim().to_string();
    }
    if let Some(m) = input.reasoning_model {
        current.reasoning_model = m.trim().to_string();
    }
    if let Some(m) = input.vision_model {
        current.vision_model = m.trim().to_string();
    }

    if input.clear_api_key.unwrap_or(false) {
        current.api_key.clear();
    } else if let Some(key) = input.api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            current.api_key = trimmed.to_string();
        }
    }

    let path = config_path(workspace_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    let text = serde_json::to_string_pretty(&current).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("保存云端模型配置失败: {e}"))?;
    // 密钥明文落在本机配置文件，收紧权限避免同机其他用户读取
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("收紧云端模型配置权限失败: {e}"))?;
    }
    Ok(current.to_public_dto())
}

/// 全局复用的 HTTP 客户端：开启连接池与 keep-alive，避免每轮 LLM/向量调用重复 TCP+TLS 握手。
fn shared_http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    let res = CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(16)
            .connect_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))
    });
    match res {
        Ok(c) => Ok(c),
        Err(e) => Err(e.clone()),
    }
}

const MAX_TRANSIENT_RETRIES: usize = 3;

pub(crate) fn is_retryable_status(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 502 | 503 | 504)
}

pub(crate) fn parse_retry_after_secs(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|secs| secs.clamp(1, 30))
}

fn backoff_delay(attempt: usize, retry_after_secs: Option<u64>) -> Duration {
    if let Some(secs) = retry_after_secs {
        return Duration::from_secs(secs);
    }
    let base_ms = 1000u64.saturating_mul(1u64 << attempt.min(3));
    let jitter_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.subsec_millis() % 450) as u64)
        .unwrap_or(150);
    Duration::from_millis((base_ms + jitter_ms).min(12_000))
}

/// 发送 JSON POST 请求并在遇到 429/502/503/504 或瞬态网络抖动时自动指数退避重试。
async fn post_json_with_retry(
    url: &str,
    api_key: &str,
    body: &Value,
    timeout_secs: u64,
    err_prefix: &str,
) -> Result<reqwest::Response, String> {
    let client = shared_http_client()?;
    let mut last_err = String::new();
    for attempt in 0..=MAX_TRANSIENT_RETRIES {
        let send_res = client
            .post(url)
            .timeout(Duration::from_secs(timeout_secs))
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await;

        match send_res {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    return Ok(resp);
                }
                if is_retryable_status(status) && attempt < MAX_TRANSIENT_RETRIES {
                    let retry_after = parse_retry_after_secs(resp.headers());
                    let body_text = resp.text().await.unwrap_or_default();
                    let excerpt: String = body_text.chars().take(180).collect();
                    last_err = format!("{err_prefix}返回 HTTP {status}：{excerpt}");
                    tokio::time::sleep(backoff_delay(attempt, retry_after)).await;
                    continue;
                }
                let body_text = resp
                    .text()
                    .await
                    .map_err(|e| format!("读取云端响应失败: {e}"))?;
                let excerpt: String = body_text.chars().take(260).collect();
                return Err(format!("{err_prefix}返回 HTTP {status}：{excerpt}"));
            }
            Err(e) => {
                last_err = format!("调用{err_prefix}失败: {e}");
                let retryable = e.is_timeout() || e.is_connect() || e.is_request();
                if retryable && attempt < MAX_TRANSIENT_RETRIES {
                    tokio::time::sleep(backoff_delay(attempt, None)).await;
                    continue;
                }
                return Err(last_err);
            }
        }
    }
    Err(last_err)
}

pub(crate) fn endpoint_url(base_url: &str, suffix: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let clean_suffix = suffix.trim_start_matches('/');
    if trimmed.ends_with(&format!("/{clean_suffix}")) {
        trimmed.to_string()
    } else {
        format!("{trimmed}/{clean_suffix}")
    }
}

/// 从模型返回文本中提取 JSON（兼容 ```json ... ``` 代码块或前后附带解释文字）
pub fn extract_json_value(raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Ok(v);
    }
    if let Some(start) = trimmed.find("```json") {
        let rest = &trimmed[start + 7..];
        if let Some(end) = rest.find("```") {
            let candidate = rest[..end].trim();
            if let Ok(v) = serde_json::from_str::<Value>(candidate) {
                return Ok(v);
            }
        }
    }
    if let Some(start) = trimmed.find('{') {
        if let Some(end) = trimmed.rfind('}') {
            if end > start {
                let candidate = &trimmed[start..=end];
                if let Ok(v) = serde_json::from_str::<Value>(candidate) {
                    return Ok(v);
                }
            }
        }
    }
    Err("云端模型返回内容无法解析为合法 JSON".to_string())
}

/// 测试云端大模型服务地址、模型名称与访问密钥是否连通
pub async fn test_connection(cfg: &CloudLlmConfig) -> Result<CloudLlmTestResult, String> {
    if !cfg.is_chat_ready() {
        return Err("请先填写服务地址、模型名称与访问密钥".to_string());
    }
    let client = shared_http_client()?;
    let url = endpoint_url(&cfg.base_url, "chat/completions");
    let started = Instant::now();
    let resp = client
        .post(&url)
        .timeout(Duration::from_secs(30))
        .bearer_auth(cfg.api_key.trim())
        .json(&json!({
            "model": cfg.model.trim(),
            "messages": [
                { "role": "user", "content": "请只回复 OK" }
            ],
            "max_tokens": 16,
            "temperature": 0.0
        }))
        .send()
        .await
        .map_err(|e| format!("请求云端模型失败: {e}"))?;

    let status = resp.status();
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("读取响应失败: {e}"))?;
    if !status.is_success() {
        let excerpt: String = body_text.chars().take(240).collect();
        return Err(format!("云端接口返回 HTTP {status}：{excerpt}"));
    }
    let parsed: Value =
        serde_json::from_str(&body_text).map_err(|e| format!("解析接口响应失败: {e}"))?;
    let reply = parsed
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or("OK")
        .trim()
        .to_string();
    Ok(CloudLlmTestResult {
        ok: true,
        latency_ms: started.elapsed().as_millis(),
        reply,
        model: cfg.model.clone(),
    })
}

/// 调用云端 OpenAI 兼容 Chat Completions 接口并要求返回结构化 JSON（支持指定分层档位）
pub async fn chat_json_with_tier(
    cfg: &CloudLlmConfig,
    tier: ModelTier,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<ChatJsonResult, String> {
    if !cfg.is_chat_ready() {
        return Err(
            "尚未配置云端大模型（请前往系统设置配置服务地址、模型名称与访问密钥）".to_string(),
        );
    }
    let url = endpoint_url(&cfg.base_url, "chat/completions");
    let body = json!({
        "model": cfg.model_for_tier(tier),
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ],
        "temperature": 0.2
    });
    let resp = post_json_with_retry(&url, cfg.api_key.trim(), &body, 120, "云端模型").await?;
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("读取云端响应失败: {e}"))?;
    let parsed: Value =
        serde_json::from_str(&body_text).map_err(|e| format!("解析云端响应失败: {e}"))?;
    let content = parsed
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let total_tokens = parsed
        .pointer("/usage/total_tokens")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let value = extract_json_value(&content)?;
    Ok(ChatJsonResult {
        value,
        total_tokens,
        raw_text: content,
    })
}

/// 调用云端 OpenAI 兼容 Chat Completions 接口并要求返回结构化 JSON（默认标准档位）
pub async fn chat_json(
    cfg: &CloudLlmConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<ChatJsonResult, String> {
    chat_json_with_tier(cfg, ModelTier::Standard, system_prompt, user_prompt).await
}

/// 调用云端 OpenAI 兼容 Chat Completions 接口并返回纯文本 Markdown 回复（支持指定分层档位）
pub async fn chat_text_with_tier(
    cfg: &CloudLlmConfig,
    tier: ModelTier,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<(String, i64), String> {
    if !cfg.is_chat_ready() {
        return Err(
            "尚未配置云端大模型（请前往系统设置配置服务地址、模型名称与访问密钥）".to_string(),
        );
    }
    let url = endpoint_url(&cfg.base_url, "chat/completions");
    let body = json!({
        "model": cfg.model_for_tier(tier),
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ],
        "temperature": 0.3
    });
    let resp = post_json_with_retry(&url, cfg.api_key.trim(), &body, 120, "云端模型").await?;
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("读取云端响应失败: {e}"))?;
    let parsed: Value =
        serde_json::from_str(&body_text).map_err(|e| format!("解析云端响应失败: {e}"))?;
    let content = parsed
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let total_tokens = parsed
        .pointer("/usage/total_tokens")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    Ok((content, total_tokens))
}

/// 调用云端 OpenAI 兼容 Chat Completions 接口并返回纯文本 Markdown 回复（默认标准档位）
pub async fn chat_text(
    cfg: &CloudLlmConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<(String, i64), String> {
    chat_text_with_tier(cfg, ModelTier::Standard, system_prompt, user_prompt).await
}

fn extract_usage_tokens(usage: &Value) -> (i64, i64, i64, i64) {
    let raw_input = usage
        .get("prompt_tokens")
        .or_else(|| usage.get("input_tokens"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let raw_output = usage
        .get("completion_tokens")
        .or_else(|| usage.get("output_tokens"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let total_tokens = usage
        .get("total_tokens")
        .and_then(Value::as_i64)
        .unwrap_or(raw_input + raw_output);
    let cached_tokens = usage
        .pointer("/prompt_tokens_details/cached_tokens")
        .or_else(|| usage.get("cache_read_input_tokens"))
        .or_else(|| usage.get("prompt_cache_hit_tokens"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let (input_tokens, output_tokens) = if raw_input == 0 && raw_output == 0 && total_tokens > 0 {
        (0, total_tokens)
    } else {
        (raw_input, raw_output)
    };
    (input_tokens, output_tokens, total_tokens, cached_tokens)
}

pub(crate) fn parse_chat_step_response(parsed: &Value) -> Result<ChatStepResult, String> {
    let message = parsed
        .pointer("/choices/0/message")
        .cloned()
        .ok_or_else(|| "云端响应缺少 choices[0].message".to_string())?;
    let content = message
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let mut tool_calls = Vec::new();
    if let Some(arr) = message.get("tool_calls").and_then(Value::as_array) {
        for (idx, tc) in arr.iter().enumerate() {
            let id = tc
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("call_{idx}"));
            let name = tc
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            let arguments = match tc.pointer("/function/arguments") {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => "{}".to_string(),
            };
            tool_calls.push(OpenAiToolCall {
                id,
                name,
                arguments,
            });
        }
    }
    let (input_tokens, output_tokens, total_tokens, cached_tokens) = parsed
        .get("usage")
        .map(extract_usage_tokens)
        .unwrap_or((0, 0, 0, 0));
    Ok(ChatStepResult {
        content,
        tool_calls,
        assistant_message: message,
        input_tokens,
        output_tokens,
        total_tokens,
        cached_tokens,
    })
}

#[derive(Default)]
struct StreamToolCallAcc {
    id: String,
    name: String,
    arguments: String,
}

#[derive(Default)]
pub(crate) struct SseStepAccumulator {
    content: String,
    tool_calls: BTreeMap<usize, StreamToolCallAcc>,
    input_tokens: i64,
    output_tokens: i64,
    total_tokens: i64,
    cached_tokens: i64,
}

impl SseStepAccumulator {
    pub(crate) fn push_sse_data<F: FnMut(&str)>(&mut self, data: &str, on_delta: &mut F) {
        let trimmed = data.trim();
        if trimmed.is_empty() || trimmed == "[DONE]" {
            return;
        }
        let Ok(parsed) = serde_json::from_str::<Value>(trimmed) else {
            return;
        };
        if let Some(usage) = parsed.get("usage").filter(|u| u.is_object()) {
            let (in_tok, out_tok, tot_tok, cached) = extract_usage_tokens(usage);
            if in_tok > 0 || out_tok > 0 || tot_tok > 0 {
                self.input_tokens = in_tok;
                self.output_tokens = out_tok;
                self.total_tokens = tot_tok;
                self.cached_tokens = cached;
            }
        }
        let Some(delta) = parsed.pointer("/choices/0/delta") else {
            return;
        };
        if let Some(text) = delta.get("content").and_then(Value::as_str) {
            if !text.is_empty() {
                self.content.push_str(text);
                on_delta(text);
            }
        }
        if let Some(arr) = delta.get("tool_calls").and_then(Value::as_array) {
            for (fallback_idx, tc) in arr.iter().enumerate() {
                let idx = tc
                    .get("index")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(fallback_idx);
                let entry = self.tool_calls.entry(idx).or_default();
                if let Some(id) = tc
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    entry.id = id.to_string();
                }
                if let Some(name) = tc.pointer("/function/name").and_then(Value::as_str) {
                    entry.name.push_str(name);
                }
                if let Some(args) = tc.pointer("/function/arguments").and_then(Value::as_str) {
                    entry.arguments.push_str(args);
                }
            }
        }
    }

    pub(crate) fn finish(self) -> ChatStepResult {
        let content = self.content.trim().to_string();
        let mut tool_calls = Vec::new();
        let mut tool_calls_json = Vec::new();
        for (idx, acc) in self.tool_calls {
            let name = acc.name.trim().to_string();
            if name.is_empty() {
                continue;
            }
            let id = if acc.id.is_empty() {
                format!("call_{idx}")
            } else {
                acc.id
            };
            let arguments = if acc.arguments.trim().is_empty() {
                "{}".to_string()
            } else {
                acc.arguments
            };
            tool_calls_json.push(json!({
                "id": id,
                "type": "function",
                "function": {
                    "name": name,
                    "arguments": arguments
                }
            }));
            tool_calls.push(OpenAiToolCall {
                id,
                name,
                arguments,
            });
        }
        let mut assistant_message = json!({
            "role": "assistant",
            "content": if content.is_empty() && !tool_calls.is_empty() {
                Value::Null
            } else {
                Value::String(content.clone())
            }
        });
        if !tool_calls_json.is_empty() {
            assistant_message["tool_calls"] = Value::Array(tool_calls_json);
        }
        ChatStepResult {
            content,
            tool_calls,
            assistant_message,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            total_tokens: self.total_tokens,
            cached_tokens: self.cached_tokens,
        }
    }
}

/// 调用云端 OpenAI 兼容 Chat Completions 接口（支持 Function Calling / tools 与分层档位）
pub async fn chat_step_with_tools_for_tier(
    cfg: &CloudLlmConfig,
    tier: ModelTier,
    messages: &[Value],
    tools: &[Value],
) -> Result<ChatStepResult, String> {
    if !cfg.is_chat_ready() {
        return Err(
            "尚未配置云端大模型（请前往系统设置配置服务地址、模型名称与访问密钥）".to_string(),
        );
    }
    let url = endpoint_url(&cfg.base_url, "chat/completions");
    let mut body = json!({
        "model": cfg.model_for_tier(tier),
        "messages": messages,
        "temperature": 0.2
    });
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools.to_vec());
        body["tool_choice"] = json!("auto");
    }
    let resp = post_json_with_retry(&url, cfg.api_key.trim(), &body, 120, "云端模型").await?;
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("读取云端响应失败: {e}"))?;
    let parsed: Value =
        serde_json::from_str(&body_text).map_err(|e| format!("解析云端响应失败: {e}"))?;
    parse_chat_step_response(&parsed)
}

/// 流式调用云端 OpenAI 兼容 Chat Completions 接口（支持 Function Calling、实时增量回调与空闲超时检测）。
/// 若上游忽略 `stream: true` 直接返回 JSON，自动无缝解析非流式响应。
pub async fn chat_step_stream_with_tools_for_tier<F>(
    cfg: &CloudLlmConfig,
    tier: ModelTier,
    messages: &[Value],
    tools: &[Value],
    mut on_delta: F,
) -> Result<ChatStepResult, String>
where
    F: FnMut(&str),
{
    if !cfg.is_chat_ready() {
        return Err(
            "尚未配置云端大模型（请前往系统设置配置服务地址、模型名称与访问密钥）".to_string(),
        );
    }
    let url = endpoint_url(&cfg.base_url, "chat/completions");
    let mut body = json!({
        "model": cfg.model_for_tier(tier),
        "messages": messages,
        "temperature": 0.2,
        "stream": true,
        "stream_options": { "include_usage": true }
    });
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools.to_vec());
        body["tool_choice"] = json!("auto");
    }
    let mut resp = post_json_with_retry(&url, cfg.api_key.trim(), &body, 180, "云端模型").await?;
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("application/json") {
        let body_text = resp
            .text()
            .await
            .map_err(|e| format!("读取云端响应失败: {e}"))?;
        let parsed: Value =
            serde_json::from_str(&body_text).map_err(|e| format!("解析云端响应失败: {e}"))?;
        let step = parse_chat_step_response(&parsed)?;
        if !step.content.is_empty() {
            on_delta(&step.content);
        }
        return Ok(step);
    }

    let mut acc = SseStepAccumulator::default();
    let mut line_buf = String::new();
    let mut first_chunk = true;
    loop {
        let idle_limit = Duration::from_secs(if first_chunk { 45 } else { 30 });
        let next = tokio::time::timeout(idle_limit, resp.chunk())
            .await
            .map_err(|_| "云端模型流式响应超时（长时间未收到新数据）".to_string())?
            .map_err(|e| format!("读取云端流式响应失败: {e}"))?;
        first_chunk = false;
        let Some(bytes) = next else {
            break;
        };
        line_buf.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(nl) = line_buf.find('\n') {
            let line = line_buf[..nl].trim_end_matches('\r').to_string();
            line_buf.drain(..=nl);
            if let Some(data) = line.strip_prefix("data:") {
                acc.push_sse_data(data, &mut on_delta);
            }
        }
    }
    if let Some(data) = line_buf.trim().strip_prefix("data:") {
        acc.push_sse_data(data, &mut on_delta);
    }
    Ok(acc.finish())
}

/// 调用云端 OpenAI 兼容 Chat Completions 接口（默认标准档位）
pub async fn chat_step_with_tools(
    cfg: &CloudLlmConfig,
    messages: &[Value],
    tools: &[Value],
) -> Result<ChatStepResult, String> {
    chat_step_with_tools_for_tier(cfg, ModelTier::Standard, messages, tools).await
}

/// 调用云端 OpenAI 兼容 Embeddings 接口，将一组文本编码为 f32 向量
pub async fn embed_texts(cfg: &CloudLlmConfig, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
    if !cfg.is_embedding_ready() {
        return Err("尚未配置向量模型名称或访问密钥".to_string());
    }
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let url = endpoint_url(&cfg.base_url, "embeddings");
    let body = json!({
        "model": cfg.embedding_model.trim(),
        "input": texts
    });
    let resp = post_json_with_retry(&url, cfg.api_key.trim(), &body, 60, "云端向量接口").await?;
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("读取向量响应失败: {e}"))?;
    let parsed: Value =
        serde_json::from_str(&body_text).map_err(|e| format!("解析向量响应失败: {e}"))?;
    let data = parsed
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "向量响应缺少 data 数组".to_string())?;

    let mut vectors: Vec<(usize, Vec<f32>)> = Vec::with_capacity(data.len());
    for (fallback_idx, item) in data.iter().enumerate() {
        let idx = item
            .get("index")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(fallback_idx);
        let arr = item
            .get("embedding")
            .and_then(Value::as_array)
            .ok_or_else(|| "向量响应缺少 embedding 数组".to_string())?;
        let vec: Vec<f32> = arr
            .iter()
            .filter_map(Value::as_f64)
            .map(|v| v as f32)
            .collect();
        vectors.push((idx, vec));
    }
    vectors.sort_by_key(|(idx, _)| *idx);
    Ok(vectors.into_iter().map(|(_, v)| v).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_config_preserves_existing_api_key_when_blank() {
        let dir = tempfile::tempdir().unwrap();
        let dto1 = save_config(
            dir.path(),
            SaveCloudLlmInput {
                base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1/".into(),
                model: "deepseek-v4.1-flash-1017".into(),
                api_key: Some("sk-secret-123".into()),
                clear_api_key: None,
                embedding_model: Some("text-embedding-v3".into()),
                fast_model: Some("qwen-turbo".into()),
                reasoning_model: Some("deepseek-r1".into()),
                vision_model: Some("qwen-vl-max".into()),
            },
        )
        .unwrap();
        assert!(dto1.has_api_key);
        assert!(dto1.configured);
        assert_eq!(dto1.fast_model, "qwen-turbo");
        assert_eq!(dto1.reasoning_model, "deepseek-r1");
        assert_eq!(dto1.vision_model, "qwen-vl-max");
        assert_eq!(
            dto1.base_url,
            "https://dashscope.aliyuncs.com/compatible-mode/v1"
        );

        // 再次保存时 api_key 留空，必须保留旧密钥；未传入的分层字段保留原值
        let dto2 = save_config(
            dir.path(),
            SaveCloudLlmInput {
                base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".into(),
                model: "deepseek-v4.1-flash-1017".into(),
                api_key: Some("  ".into()),
                clear_api_key: None,
                embedding_model: Some("text-embedding-v3".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(dto2.has_api_key);
        assert_eq!(dto2.fast_model, "qwen-turbo");
        let loaded = load_config(dir.path());
        assert_eq!(loaded.api_key, "sk-secret-123");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(config_path(dir.path()))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn model_tier_routing_falls_back_to_default_model() {
        let cfg = CloudLlmConfig {
            base_url: "https://api.example.com/v1".into(),
            model: "default-main".into(),
            api_key: "sk-test".into(),
            fast_model: "fast-mini".into(),
            reasoning_model: String::new(),
            vision_model: "vl-pro".into(),
            ..Default::default()
        };
        assert_eq!(cfg.model_for_tier(ModelTier::Fast), "fast-mini");
        assert_eq!(cfg.model_for_tier(ModelTier::Standard), "default-main");
        assert_eq!(cfg.model_for_tier(ModelTier::Reasoning), "default-main");
        assert_eq!(cfg.model_for_tier(ModelTier::Vision), "vl-pro");
    }

    #[test]
    fn extract_json_handles_fenced_and_wrapped_output() {
        let fenced = "分析如下：\n```json\n{\"insights\": [{\"title\": \"测试\"}]}\n```\n结束";
        let v = extract_json_value(fenced).unwrap();
        assert_eq!(v["insights"][0]["title"], "测试");
    }

    #[test]
    fn parse_chat_step_response_handles_tool_calls_and_cached_tokens() {
        let tool_resp = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {
                            "name": "create_subtask",
                            "arguments": "{\"title\":\"修复Bug\"}"
                        }
                    }]
                }
            }],
            "usage": {
                "prompt_tokens": 96,
                "completion_tokens": 32,
                "total_tokens": 128,
                "prompt_tokens_details": { "cached_tokens": 64 }
            }
        });
        let step = parse_chat_step_response(&tool_resp).unwrap();
        assert_eq!(step.input_tokens, 96);
        assert_eq!(step.output_tokens, 32);
        assert_eq!(step.total_tokens, 128);
        assert_eq!(step.cached_tokens, 64);
        assert_eq!(step.tool_calls.len(), 1);
        assert_eq!(step.tool_calls[0].name, "create_subtask");
        assert!(step.content.is_empty());
    }

    #[test]
    fn sse_step_accumulator_merges_content_tool_calls_and_usage() {
        let mut acc = SseStepAccumulator::default();
        let mut deltas = String::new();
        acc.push_sse_data(
            r#"{"choices":[{"delta":{"content":"正在分析"}}]}"#,
            &mut |d| deltas.push_str(d),
        );
        acc.push_sse_data(
            r#"{"choices":[{"delta":{"content":"结果","tool_calls":[{"index":0,"id":"c1","function":{"name":"search_workspace_docs","arguments":"{\"query\":"}}]}}]}"#,
            &mut |d| deltas.push_str(d),
        );
        acc.push_sse_data(
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"ERP\"}"}}]}}]}"#,
            &mut |d| deltas.push_str(d),
        );
        acc.push_sse_data(
            r#"{"usage":{"prompt_tokens":200,"completion_tokens":50,"total_tokens":250,"cache_read_input_tokens":120}}"#,
            &mut |d| deltas.push_str(d),
        );
        acc.push_sse_data("[DONE]", &mut |d| deltas.push_str(d));
        let res = acc.finish();
        assert_eq!(deltas, "正在分析结果");
        assert_eq!(res.content, "正在分析结果");
        assert_eq!(res.tool_calls.len(), 1);
        assert_eq!(res.tool_calls[0].id, "c1");
        assert_eq!(res.tool_calls[0].name, "search_workspace_docs");
        assert_eq!(res.tool_calls[0].arguments, r#"{"query":"ERP"}"#);
        assert_eq!(res.total_tokens, 250);
        assert_eq!(res.cached_tokens, 120);
    }

    #[test]
    fn retryable_status_and_retry_after_parsing() {
        assert!(is_retryable_status(reqwest::StatusCode::TOO_MANY_REQUESTS));
        assert!(is_retryable_status(reqwest::StatusCode::BAD_GATEWAY));
        assert!(is_retryable_status(
            reqwest::StatusCode::SERVICE_UNAVAILABLE
        ));
        assert!(!is_retryable_status(reqwest::StatusCode::BAD_REQUEST));
        assert!(!is_retryable_status(reqwest::StatusCode::UNAUTHORIZED));

        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::RETRY_AFTER,
            reqwest::header::HeaderValue::from_static("5"),
        );
        assert_eq!(parse_retry_after_secs(&headers), Some(5));
    }

    #[test]
    fn endpoint_url_handles_non_v1_bases_and_avoids_duplicate_suffix() {
        assert_eq!(
            endpoint_url("https://api.openai.com/v1/", "chat/completions"),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            endpoint_url(
                "https://ark.cn-beijing.volces.com/api/v3",
                "chat/completions"
            ),
            "https://ark.cn-beijing.volces.com/api/v3/chat/completions"
        );
        assert_eq!(
            endpoint_url(
                "https://open.bigmodel.cn/api/paas/v4/chat/completions/",
                "chat/completions"
            ),
            "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        );
    }
}
