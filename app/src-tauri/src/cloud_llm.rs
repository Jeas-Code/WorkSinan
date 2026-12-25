use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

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
}

/// 返回给前端的脱敏配置视图：绝不回传明文 API Key
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudLlmPublicDto {
    pub base_url: String,
    pub model: String,
    pub has_api_key: bool,
    pub embedding_model: String,
    pub configured: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCloudLlmInput {
    pub base_url: String,
    pub model: String,
    /// 留空表示保留已配置的访问密钥；传入新值则更新
    pub api_key: Option<String>,
    pub clear_api_key: Option<bool>,
    pub embedding_model: Option<String>,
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

    pub fn to_public_dto(&self) -> CloudLlmPublicDto {
        CloudLlmPublicDto {
            base_url: self.base_url.clone(),
            model: self.model.clone(),
            has_api_key: !self.api_key.trim().is_empty(),
            embedding_model: self.embedding_model.clone(),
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

fn build_http_client(timeout_secs: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))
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
    let client = build_http_client(30)?;
    let url = endpoint_url(&cfg.base_url, "chat/completions");
    let started = Instant::now();
    let resp = client
        .post(&url)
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

/// 调用云端 OpenAI 兼容 Chat Completions 接口并要求返回结构化 JSON
pub async fn chat_json(
    cfg: &CloudLlmConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<ChatJsonResult, String> {
    if !cfg.is_chat_ready() {
        return Err(
            "尚未配置云端大模型（请前往系统设置配置服务地址、模型名称与访问密钥）".to_string(),
        );
    }
    let client = build_http_client(120)?;
    let url = endpoint_url(&cfg.base_url, "chat/completions");
    let resp = client
        .post(&url)
        .bearer_auth(cfg.api_key.trim())
        .json(&json!({
            "model": cfg.model.trim(),
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ],
            "temperature": 0.2
        }))
        .send()
        .await
        .map_err(|e| format!("调用云端模型失败: {e}"))?;

    let status = resp.status();
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("读取云端响应失败: {e}"))?;
    if !status.is_success() {
        let excerpt: String = body_text.chars().take(260).collect();
        return Err(format!("云端模型返回 HTTP {status}：{excerpt}"));
    }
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

/// 调用云端 OpenAI 兼容 Chat Completions 接口并返回纯文本 Markdown 回复（供 cloud_llm 模式数字员工使用）
pub async fn chat_text(
    cfg: &CloudLlmConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<(String, i64), String> {
    if !cfg.is_chat_ready() {
        return Err(
            "尚未配置云端大模型（请前往系统设置配置服务地址、模型名称与访问密钥）".to_string(),
        );
    }
    let client = build_http_client(120)?;
    let url = endpoint_url(&cfg.base_url, "chat/completions");
    let resp = client
        .post(&url)
        .bearer_auth(cfg.api_key.trim())
        .json(&json!({
            "model": cfg.model.trim(),
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ],
            "temperature": 0.3
        }))
        .send()
        .await
        .map_err(|e| format!("调用云端模型失败: {e}"))?;

    let status = resp.status();
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("读取云端响应失败: {e}"))?;
    if !status.is_success() {
        let excerpt: String = body_text.chars().take(260).collect();
        return Err(format!("云端模型返回 HTTP {status}：{excerpt}"));
    }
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
    let raw_input = parsed
        .pointer("/usage/prompt_tokens")
        .or_else(|| parsed.pointer("/usage/input_tokens"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let raw_output = parsed
        .pointer("/usage/completion_tokens")
        .or_else(|| parsed.pointer("/usage/output_tokens"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let total_tokens = parsed
        .pointer("/usage/total_tokens")
        .and_then(Value::as_i64)
        .unwrap_or(raw_input + raw_output);
    let (input_tokens, output_tokens) = if raw_input == 0 && raw_output == 0 && total_tokens > 0 {
        (0, total_tokens)
    } else {
        (raw_input, raw_output)
    };
    Ok(ChatStepResult {
        content,
        tool_calls,
        assistant_message: message,
        input_tokens,
        output_tokens,
        total_tokens,
    })
}

/// 调用云端 OpenAI 兼容 Chat Completions 接口（支持 Function Calling / tools）
pub async fn chat_step_with_tools(
    cfg: &CloudLlmConfig,
    messages: &[Value],
    tools: &[Value],
) -> Result<ChatStepResult, String> {
    if !cfg.is_chat_ready() {
        return Err(
            "尚未配置云端大模型（请前往系统设置配置服务地址、模型名称与访问密钥）".to_string(),
        );
    }
    let client = build_http_client(120)?;
    let url = endpoint_url(&cfg.base_url, "chat/completions");
    let mut body = json!({
        "model": cfg.model.trim(),
        "messages": messages,
        "temperature": 0.2
    });
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools.to_vec());
        body["tool_choice"] = json!("auto");
    }
    let resp = client
        .post(&url)
        .bearer_auth(cfg.api_key.trim())
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("调用云端模型失败: {e}"))?;

    let status = resp.status();
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("读取云端响应失败: {e}"))?;
    if !status.is_success() {
        let excerpt: String = body_text.chars().take(260).collect();
        return Err(format!("云端模型返回 HTTP {status}：{excerpt}"));
    }
    let parsed: Value =
        serde_json::from_str(&body_text).map_err(|e| format!("解析云端响应失败: {e}"))?;
    parse_chat_step_response(&parsed)
}

/// 调用云端 OpenAI 兼容 Embeddings 接口，将一组文本编码为 f32 向量
pub async fn embed_texts(cfg: &CloudLlmConfig, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
    if !cfg.is_embedding_ready() {
        return Err("尚未配置向量模型名称或访问密钥".to_string());
    }
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let client = build_http_client(60)?;
    let url = endpoint_url(&cfg.base_url, "embeddings");
    let resp = client
        .post(&url)
        .bearer_auth(cfg.api_key.trim())
        .json(&json!({
            "model": cfg.embedding_model.trim(),
            "input": texts
        }))
        .send()
        .await
        .map_err(|e| format!("调用云端向量接口失败: {e}"))?;

    let status = resp.status();
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("读取向量响应失败: {e}"))?;
    if !status.is_success() {
        let excerpt: String = body_text.chars().take(240).collect();
        return Err(format!("云端向量接口返回 HTTP {status}：{excerpt}"));
    }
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
            },
        )
        .unwrap();
        assert!(dto1.has_api_key);
        assert!(dto1.configured);
        assert_eq!(
            dto1.base_url,
            "https://dashscope.aliyuncs.com/compatible-mode/v1"
        );

        // 再次保存时 api_key 留空，必须保留旧密钥
        let dto2 = save_config(
            dir.path(),
            SaveCloudLlmInput {
                base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".into(),
                model: "deepseek-v4.1-flash-1017".into(),
                api_key: Some("  ".into()),
                clear_api_key: None,
                embedding_model: Some("text-embedding-v3".into()),
            },
        )
        .unwrap();
        assert!(dto2.has_api_key);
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
    fn extract_json_handles_fenced_and_wrapped_output() {
        let fenced = "分析如下：\n```json\n{\"insights\": [{\"title\": \"测试\"}]}\n```\n结束";
        let v = extract_json_value(fenced).unwrap();
        assert_eq!(v["insights"][0]["title"], "测试");
    }

    #[test]
    fn parse_chat_step_response_handles_tool_calls_and_final_text() {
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
            "usage": { "prompt_tokens": 96, "completion_tokens": 32, "total_tokens": 128 }
        });
        let step = parse_chat_step_response(&tool_resp).unwrap();
        assert_eq!(step.input_tokens, 96);
        assert_eq!(step.output_tokens, 32);
        assert_eq!(step.total_tokens, 128);
        assert_eq!(step.tool_calls.len(), 1);
        assert_eq!(step.tool_calls[0].name, "create_subtask");
        assert!(step.content.is_empty());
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
