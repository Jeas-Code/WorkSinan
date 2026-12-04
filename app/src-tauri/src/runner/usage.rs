use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::Value;

use crate::db;

use super::EventSink;

/// 用量解析器抽象：新增工具输出格式时只需实现该 Trait 并注册到解析链。
pub trait UsageParser: Send + Sync {
    fn parse_line(&self, line: &str) -> Option<ParsedUsage>;
}

pub struct JsonUsageParser;
impl UsageParser for JsonUsageParser {
    fn parse_line(&self, line: &str) -> Option<ParsedUsage> {
        parse_usage(line, Some("json"))
    }
}

pub struct TextUsageParser;
impl UsageParser for TextUsageParser {
    fn parse_line(&self, line: &str) -> Option<ParsedUsage> {
        parse_usage(line, Some("text"))
    }
}

pub struct AutoUsageParser;
impl UsageParser for AutoUsageParser {
    fn parse_line(&self, line: &str) -> Option<ParsedUsage> {
        parse_usage(line, Some("auto"))
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Usage {
    pub(crate) input_tokens: i64,
    pub(crate) output_tokens: i64,
    pub(crate) cost_usd: f64,
}

impl Usage {
    pub(crate) fn merge(&mut self, other: Usage) {
        // 优先采用最后一条结构化汇总值：Claude Code / Codex 的 JSON 输出会在末尾给出累计用量
        if other.input_tokens > 0 {
            self.input_tokens = other.input_tokens;
        }
        if other.output_tokens > 0 {
            self.output_tokens = other.output_tokens;
        }
        if other.cost_usd > 0.0 {
            self.cost_usd = other.cost_usd;
        }
    }

    /// 逐条累加：适用于每轮只输出增量用量的 CLI（如 Codex 多轮事件流）
    pub(crate) fn add(&mut self, other: Usage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cost_usd += other.cost_usd;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.input_tokens == 0 && self.output_tokens == 0 && self.cost_usd == 0.0
    }
}

fn json_number(value: &Value, keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Some(n) = value.get(*key).and_then(|v| v.as_f64()) {
            return Some(n);
        }
    }
    None
}

/// 从一段 JSON 解析出的用量。同一行可能既带累计值又带本行增量：
/// Codex 的 `token_count` 事件就同时给出 `total_token_usage` 与
/// `last_token_usage`，只取其中一种会重复计算或漏算。
#[derive(Debug, Clone, Copy, Default)]
pub struct ParsedUsage {
    pub(crate) cumulative: Usage,
    pub(crate) incremental: Usage,
    pub(crate) source: &'static str,
}

impl ParsedUsage {
    pub(crate) fn is_empty(&self) -> bool {
        self.cumulative.is_empty() && self.incremental.is_empty()
    }
}

/// 读取一个 usage 对象里的 token / 费用字段。
///
/// Claude 的 `input_tokens` 不含缓存命中部分，缓存 token 单独列出；
/// 这里把它们合并进输入 token，否则「本月 Token」会明显偏低。
fn usage_from_object(value: &Value) -> Usage {
    let mut usage = Usage::default();
    if let Some(n) = json_number(value, &["input_tokens", "inputTokens", "prompt_tokens"]) {
        usage.input_tokens = n as i64;
    }
    if let Some(n) = json_number(
        value,
        &["output_tokens", "outputTokens", "completion_tokens"],
    ) {
        usage.output_tokens = n as i64;
    }
    for key in [
        "cache_read_input_tokens",
        "cacheReadInputTokens",
        "cache_creation_input_tokens",
        "cacheCreationInputTokens",
    ] {
        if let Some(n) = value.get(key).and_then(|v| v.as_f64()) {
            usage.input_tokens += n as i64;
        }
    }
    if let Some(n) = json_number(
        value,
        &[
            "estimated_cost_usd",
            "total_cost_usd",
            "cost_usd",
            "costUSD",
        ],
    ) {
        usage.cost_usd = n;
    }
    usage
}

fn merge_usage(target: &mut Usage, other: Usage) {
    if target.input_tokens == 0 {
        target.input_tokens = other.input_tokens;
    }
    if target.output_tokens == 0 {
        target.output_tokens = other.output_tokens;
    }
    if target.cost_usd == 0.0 {
        target.cost_usd = other.cost_usd;
    }
}

/// 按事件类型判断用量是「累计值」还是「本行增量」。
fn usage_from_event(value: &Value) -> ParsedUsage {
    let mut parsed = ParsedUsage::default();

    // Codex 0.16x：{"type":"token_count","info":{"total_token_usage":{…},"last_token_usage":{…}}}
    if let Some(info) = value.get("info") {
        if let Some(total) = info.get("total_token_usage") {
            merge_usage(&mut parsed.cumulative, usage_from_object(total));
        }
        if let Some(last) = info.get("last_token_usage") {
            merge_usage(&mut parsed.incremental, usage_from_object(last));
        }
    }

    // 会话日志把事件包在 payload 里，兼容这种嵌套结构
    if let Some(payload) = value.get("payload") {
        let nested = usage_from_event(payload);
        merge_usage(&mut parsed.cumulative, nested.cumulative);
        merge_usage(&mut parsed.incremental, nested.incremental);
    }

    let event_type = value.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match event_type {
        // Claude Code stream-json 的终态事件：usage 为整轮累计，费用也在顶层
        "result" => {
            if let Some(usage) = value.get("usage") {
                merge_usage(&mut parsed.cumulative, usage_from_object(usage));
            }
            if let Some(n) = json_number(
                value,
                &[
                    "total_cost_usd",
                    "estimated_cost_usd",
                    "cost_usd",
                    "costUSD",
                ],
            ) {
                parsed.cumulative.cost_usd = n;
            }
        }
        // Claude Code 每条 assistant 消息只带本轮增量
        "assistant" => {
            if let Some(usage) = value
                .get("message")
                .and_then(|m| m.get("usage"))
                .or_else(|| value.get("usage"))
            {
                merge_usage(&mut parsed.incremental, usage_from_object(usage));
            }
        }
        // Codex 每轮结束时给出累计用量
        "turn.completed" => {
            if let Some(usage) = value.get("usage") {
                merge_usage(&mut parsed.cumulative, usage_from_object(usage));
            }
        }
        _ => {}
    }

    if parsed.is_empty() {
        // 无类型信息的通用输出：顶层 usage / message.usage / 顶层字段
        if let Some(usage) = value.get("usage") {
            merge_usage(&mut parsed.cumulative, usage_from_object(usage));
        } else if let Some(usage) = value.get("message").and_then(|m| m.get("usage")) {
            merge_usage(&mut parsed.cumulative, usage_from_object(usage));
        } else {
            let usage = usage_from_object(value);
            if !usage.is_empty() {
                parsed.cumulative = usage;
            }
        }
        if let Some(n) = json_number(
            value,
            &[
                "estimated_cost_usd",
                "total_cost_usd",
                "cost_usd",
                "costUSD",
            ],
        ) {
            parsed.cumulative.cost_usd = n;
        }
    }

    parsed
}

pub(crate) fn parse_usage(line: &str, mode: Option<&str>) -> Option<ParsedUsage> {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix("[stderr]").unwrap_or(trimmed).trim();
    let mode = mode.unwrap_or("auto");

    if mode != "text" && trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            let parsed = usage_from_event(&value);
            if !parsed.is_empty() {
                return Some(ParsedUsage {
                    source: "json",
                    ..parsed
                });
            }
        }
    }
    if mode == "json" {
        return None;
    }

    let lower = trimmed.to_lowercase();
    if !(lower.contains("token") || lower.contains("cost")) {
        return None;
    }

    fn number_after(text: &str, key: &str) -> Option<f64> {
        let pos = text.find(key)?;
        let rest = &text[pos + key.len()..];
        let mut num = String::new();
        let mut started = false;
        for ch in rest.chars() {
            if ch.is_ascii_digit() || ch == '.' {
                started = true;
                num.push(ch);
            } else if started {
                break;
            } else if ch == ':' || ch == '=' || ch.is_whitespace() {
                continue;
            } else {
                break;
            }
        }
        num.parse::<f64>().ok()
    }

    let mut usage = Usage::default();
    if let Some(n) = number_after(&lower, "input token") {
        usage.input_tokens = n as i64;
    } else if let Some(n) = number_after(&lower, "input_tokens") {
        usage.input_tokens = n as i64;
    }
    if let Some(n) = number_after(&lower, "output token") {
        usage.output_tokens = n as i64;
    } else if let Some(n) = number_after(&lower, "output_tokens") {
        usage.output_tokens = n as i64;
    }
    if let Some(n) = number_after(&lower, "cost") {
        usage.cost_usd = n;
    }
    if usage.is_empty() {
        None
    } else {
        Some(ParsedUsage {
            cumulative: usage,
            incremental: Usage::default(),
            source: "text",
        })
    }
}

/// 工具不输出百分比时的进度估算：随时间向 92% 渐近，避免进度条长时间停在 5%
pub(crate) fn estimate_progress(elapsed: Duration) -> i64 {
    let seconds = elapsed.as_secs_f64();
    let value = 10.0 + 82.0 * (1.0 - (-seconds / 150.0).exp());
    (value.round() as i64).clamp(10, 92)
}

pub(crate) fn publish_progress(
    db_handle: &Arc<Mutex<Connection>>,
    sink: &Arc<dyn EventSink>,
    task_id: &str,
    progress: i64,
) {
    if let Ok(conn) = db_handle.lock() {
        let _ = db::set_task_progress(&conn, task_id, progress);
    }
    sink.status(task_id, "running", progress);
}

pub(crate) fn parse_progress(line: &str) -> Option<i64> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let mut j = i;
            while j > 0 && bytes[j - 1].is_ascii_digit() {
                j -= 1;
            }
            if j < i {
                if let Ok(value) = line[j..i].parse::<i64>() {
                    return Some(value.clamp(0, 100));
                }
            }
        }
        i += 1;
    }
    None
}
