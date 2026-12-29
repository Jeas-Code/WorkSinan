use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::WebToolsConfig;
use crate::workspace;

use super::McpShared;

const MAX_FETCH_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_MAX_CHARS: usize = 8_000;
const HARD_MAX_CHARS: usize = 16_000;
const MAX_REDIRECTS: usize = 5;
const WORKSINAN_USER_AGENT: &str = "WorkSinan-MCP/0.3";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchItem {
    pub title: String,
    pub url: String,
    pub snippet: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_date: Option<String>,
}

fn web_config(state: &Arc<McpShared>) -> Result<WebToolsConfig, String> {
    state
        .cfg
        .read()
        .map(|bundle| bundle.tools.web_tools.clone())
        .map_err(|_| "读取联网工具配置失败".to_string())
}

fn resolve_search_api_key(cfg: &WebToolsConfig) -> Option<String> {
    if let Some(direct) = cfg
        .search_api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(direct.to_string());
    }
    let env_name = cfg.search_api_key_env.trim();
    if env_name.is_empty() {
        return None;
    }
    std::env::var(env_name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// 判断主机名是否属于本地或内网保留域名
pub(crate) fn is_blocked_hostname(host: &str) -> bool {
    let lower = host.trim().trim_end_matches('.').to_ascii_lowercase();
    lower.is_empty()
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
}

/// 校验主机名是否命中域名白名单（白名单为空时放行公网域名）
pub(crate) fn is_domain_allowed(host: &str, allowed_domains: &[String]) -> bool {
    if allowed_domains.is_empty() {
        return true;
    }
    let lower_host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    allowed_domains.iter().any(|rule| {
        let clean = rule
            .trim()
            .trim_start_matches("*.")
            .trim_start_matches('.')
            .to_ascii_lowercase();
        !clean.is_empty() && (lower_host == clean || lower_host.ends_with(&format!(".{clean}")))
    })
}

/// 判断 IP 是否属于回环、内网、链路本地、组播或未指定地址（SSRF 防护）
pub(crate) fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6),
    }
}

fn is_blocked_ipv4(v4: Ipv4Addr) -> bool {
    let oct = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_documentation()
        || v4.is_multicast()
        || v4.is_unspecified()
        || (oct[0] == 100 && (oct[1] & 0b1100_0000) == 64)
        || oct[0] == 0
        || (oct[0] == 192 && oct[1] == 0 && oct[2] == 0)
        || (oct[0] == 198 && (oct[1] == 18 || oct[1] == 19))
        || oct[0] >= 240
}

fn is_blocked_ipv6(v6: Ipv6Addr) -> bool {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return is_blocked_ipv4(v4);
    }
    let seg0 = v6.segments()[0];
    v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || (seg0 & 0xfe00) == 0xfc00
        || (seg0 & 0xffc0) == 0xfe80
        || (seg0 & 0xffc0) == 0xfec0
}

/// 校验目标 URL 合法性、域名白名单与字面量内网拦截
pub(crate) fn validate_url_syntax_and_policy(
    raw_url: &str,
    allowed_domains: &[String],
) -> Result<Url, String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err("URL 不能为空".to_string());
    }
    let url = Url::parse(trimmed).map_err(|e| format!("无效 URL: {e}"))?;
    match url.scheme() {
        "http" | "https" => {}
        other => return Err(format!("仅允许 http/https 协议，拒绝协议: {other}")),
    }
    let Some(host) = url.host_str() else {
        return Err("URL 缺少有效主机名".to_string());
    };
    let lower_host = host.trim_end_matches('.').to_ascii_lowercase();
    if is_blocked_hostname(&lower_host) {
        return Err(format!(
            "安全策略拦截：禁止访问本地或内网域名 ({lower_host})"
        ));
    }
    if let Ok(ip) = lower_host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
    {
        if is_blocked_ip(ip) {
            return Err(format!("安全策略拦截：禁止访问回环或私网 IP ({ip})"));
        }
    }
    if !is_domain_allowed(&lower_host, allowed_domains) {
        return Err(format!(
            "域名 {lower_host} 不在 web_tools.allowed_domains 白名单内"
        ));
    }
    Ok(url)
}

/// 解析目标主机 DNS 并校验全部解析 IP 均为公网地址（返回已校验地址供 reqwest 固定解析，防 DNS Rebinding）
pub(crate) async fn resolve_and_verify_public_dns(
    url: &Url,
) -> Result<(String, Vec<SocketAddr>), String> {
    let Some(host) = url.host_str() else {
        return Err("URL 缺少主机名".to_string());
    };
    let port = url.port_or_known_default().unwrap_or(443);
    let clean_host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(format!("安全策略拦截：禁止访问私网 IP ({ip})"));
        }
        return Ok((clean_host.to_string(), vec![SocketAddr::new(ip, port)]));
    }
    let addrs = tokio::net::lookup_host((clean_host, port))
        .await
        .map_err(|e| format!("DNS 解析失败 ({clean_host}): {e}"))?;
    let mut verified = Vec::new();
    for sock in addrs {
        if is_blocked_ip(sock.ip()) {
            return Err(format!(
                "安全策略拦截：域名 {clean_host} 解析到非公网地址 {}",
                sock.ip()
            ));
        }
        verified.push(sock);
    }
    if verified.is_empty() {
        return Err(format!("DNS 未返回有效地址: {clean_host}"));
    }
    Ok((clean_host.to_string(), verified))
}

/// 轻量 HTML 转纯文本：移除 script/style/noscript/svg/注释，保留段落换行并解码常见 HTML 实体
pub(crate) fn html_to_clean_text(html: &str) -> String {
    let without_blocks = strip_ignored_html_blocks(html);
    let mut out = String::with_capacity(without_blocks.len().min(32_768));
    let mut in_tag = false;
    let mut tag_buf = String::new();

    for ch in without_blocks.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
            continue;
        }
        if in_tag {
            if ch == '>' {
                in_tag = false;
                let tag = tag_buf
                    .trim()
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(
                    tag.as_str(),
                    "p" | "div"
                        | "br"
                        | "li"
                        | "tr"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "section"
                        | "article"
                        | "blockquote"
                        | "pre"
                        | "hr"
                ) && !out.ends_with('\n')
                {
                    out.push('\n');
                }
            } else if tag_buf.len() < 32 {
                tag_buf.push(ch);
            }
            continue;
        }
        out.push(ch);
    }

    let decoded = decode_html_entities(&out);
    normalize_blank_lines(&decoded)
}

fn strip_ignored_html_blocks(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let lower_bytes = lower.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0usize;

    while i < len {
        if lower_bytes[i..].starts_with(b"<!--") {
            if let Some(end_rel) = lower[i + 4..].find("-->") {
                i = i + 4 + end_rel + 3;
                continue;
            }
            break;
        }
        let mut skipped = false;
        for tag in ["script", "style", "noscript", "svg"] {
            let open_pat = format!("<{tag}");
            if lower[i..].starts_with(&open_pat) {
                let next_ch = lower_bytes.get(i + open_pat.len()).copied();
                if matches!(next_ch, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')) {
                    // 先定位起始标签结束符 `>`，支持自闭合 `<svg .../>` 避免吞掉后续正文
                    let Some(open_gt_rel) = lower[i + open_pat.len()..].find('>') else {
                        i = len;
                        skipped = true;
                        break;
                    };
                    let open_end = i + open_pat.len() + open_gt_rel;
                    let before_gt = lower[i + open_pat.len()..open_end].trim_end();
                    if before_gt.ends_with('/') {
                        i = open_end + 1;
                        skipped = true;
                        break;
                    }
                    let close_prefix = format!("</{tag}");
                    let mut search_from = open_end + 1;
                    let mut matched_close = None;
                    while let Some(rel) = lower[search_from..].find(&close_prefix) {
                        let pos = search_from + rel + close_prefix.len();
                        let rest = &lower[pos..];
                        let trimmed = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
                        if trimmed.starts_with('>') {
                            let ws_len = rest.len() - trimmed.len();
                            matched_close = Some(pos + ws_len + 1);
                            break;
                        }
                        search_from = pos;
                    }
                    i = matched_close.unwrap_or(len);
                    skipped = true;
                    break;
                }
            }
        }
        if skipped {
            continue;
        }
        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn decode_html_entities(input: &str) -> String {
    input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…")
}

fn normalize_blank_lines(input: &str) -> String {
    let mut lines = Vec::new();
    let mut prev_empty = true;
    for raw in input.lines() {
        let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            if !prev_empty {
                lines.push(String::new());
                prev_empty = true;
            }
        } else {
            lines.push(collapsed);
            prev_empty = false;
        }
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

fn extract_html_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let gt = lower[start..].find('>')?;
    let content_start = start + gt + 1;
    let end = lower[content_start..].find("</title>")?;
    let raw = &html[content_start..content_start + end];
    let title = decode_html_entities(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        None
    } else {
        Some(title)
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> (String, bool) {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            return (out, true);
        }
        out.push(ch);
    }
    (out, false)
}

pub(crate) fn parse_tavily_response(payload: &Value, limit: usize) -> Vec<WebSearchItem> {
    payload
        .get("results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(limit)
                .filter_map(|item| {
                    let url = item.get("url").and_then(Value::as_str)?.trim().to_string();
                    if url.is_empty() {
                        return None;
                    }
                    let title = item
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(&url)
                        .trim()
                        .to_string();
                    let snippet = item
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let published_date = item
                        .get("published_date")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    Some(WebSearchItem {
                        title,
                        url,
                        snippet,
                        published_date,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn parse_brave_response(payload: &Value, limit: usize) -> Vec<WebSearchItem> {
    payload
        .pointer("/web/results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(limit)
                .filter_map(|item| {
                    let url = item.get("url").and_then(Value::as_str)?.trim().to_string();
                    if url.is_empty() {
                        return None;
                    }
                    let title = item
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(&url)
                        .trim()
                        .to_string();
                    let snippet = item
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let published_date = item
                        .get("age")
                        .or_else(|| item.get("page_age"))
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    Some(WebSearchItem {
                        title,
                        url,
                        snippet,
                        published_date,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn parse_serper_response(payload: &Value, limit: usize) -> Vec<WebSearchItem> {
    payload
        .get("organic")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(limit)
                .filter_map(|item| {
                    let url = item.get("link").and_then(Value::as_str)?.trim().to_string();
                    if url.is_empty() {
                        return None;
                    }
                    let title = item
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(&url)
                        .trim()
                        .to_string();
                    let snippet = item
                        .get("snippet")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let published_date = item
                        .get("date")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    Some(WebSearchItem {
                        title,
                        url,
                        snippet,
                        published_date,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn parse_searxng_response(payload: &Value, limit: usize) -> Vec<WebSearchItem> {
    payload
        .get("results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(limit)
                .filter_map(|item| {
                    let url = item.get("url").and_then(Value::as_str)?.trim().to_string();
                    if url.is_empty() {
                        return None;
                    }
                    let title = item
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(&url)
                        .trim()
                        .to_string();
                    let snippet = item
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let published_date = item
                        .get("publishedDate")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    Some(WebSearchItem {
                        title,
                        url,
                        snippet,
                        published_date,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn require_search_endpoint(cfg: &WebToolsConfig, provider: &str) -> Result<String, String> {
    if let Some(ep) = cfg
        .search_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(ep.to_string());
    }
    if provider == "searxng" {
        if let Some(base) = cfg
            .searxng_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(format!("{}/search", base.trim_end_matches('/')));
        }
    }
    Err(format!(
        "未配置 {provider} 搜索端点：请在 config/tools.yaml 的 web_tools.search_endpoint 中填写对应搜索 API 地址"
    ))
}

pub(super) async fn web_search_impl(
    state: &Arc<McpShared>,
    arguments: &Value,
) -> Result<Value, String> {
    let cfg = web_config(state)?;
    if !cfg.enabled {
        return Err("原生联网工具已在 tools.yaml（web_tools.enabled=false）中关闭".to_string());
    }
    let query = arguments
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "缺少 query 搜索关键词".to_string())?;
    let limit = arguments
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(5)
        .clamp(1, 10) as usize;
    let topic = arguments
        .get("topic")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("general");

    let provider = cfg.search_provider.trim().to_ascii_lowercase();
    let endpoint = require_search_endpoint(&cfg, &provider)?;
    let timeout = Duration::from_secs(cfg.fetch_timeout_seconds.clamp(3, 60));
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .user_agent(WORKSINAN_USER_AGENT)
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;

    let items = match provider.as_str() {
        "tavily" => {
            let api_key = resolve_search_api_key(&cfg).ok_or_else(|| {
                format!(
                    "未配置 Tavily API Key：请设置环境变量 {} 或在 tools.yaml 的 web_tools.search_api_key 中填写",
                    cfg.search_api_key_env
                )
            })?;
            let resp = client
                .post(&endpoint)
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .json(&json!({
                    "query": query,
                    "max_results": limit,
                    "topic": if topic == "news" { "news" } else { "general" },
                    "search_depth": "basic"
                }))
                .send()
                .await
                .map_err(|e| format!("Tavily 搜索请求失败: {e}"))?;
            if !resp.status().is_success() {
                let code = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(format!("Tavily 返回错误状态 {code}: {body}"));
            }
            let payload: Value = resp
                .json()
                .await
                .map_err(|e| format!("解析 Tavily 响应失败: {e}"))?;
            parse_tavily_response(&payload, limit)
        }
        "brave" => {
            let api_key = resolve_search_api_key(&cfg).ok_or_else(|| {
                format!(
                    "未配置 Brave Search API Key：请设置环境变量 {} 或在 tools.yaml 中填写",
                    cfg.search_api_key_env
                )
            })?;
            let resp = client
                .get(&endpoint)
                .header("X-Subscription-Token", api_key)
                .header(ACCEPT, "application/json")
                .query(&[
                    ("q", query),
                    ("count", &limit.to_string()),
                    ("text_decorations", "false"),
                ])
                .send()
                .await
                .map_err(|e| format!("Brave 搜索请求失败: {e}"))?;
            if !resp.status().is_success() {
                let code = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(format!("Brave 返回错误状态 {code}: {body}"));
            }
            let payload: Value = resp
                .json()
                .await
                .map_err(|e| format!("解析 Brave 响应失败: {e}"))?;
            parse_brave_response(&payload, limit)
        }
        "serper" => {
            let api_key = resolve_search_api_key(&cfg).ok_or_else(|| {
                format!(
                    "未配置 Serper API Key：请设置环境变量 {} 或在 tools.yaml 中填写",
                    cfg.search_api_key_env
                )
            })?;
            let resp = client
                .post(&endpoint)
                .header("X-API-KEY", api_key)
                .json(&json!({ "q": query, "num": limit }))
                .send()
                .await
                .map_err(|e| format!("Serper 搜索请求失败: {e}"))?;
            if !resp.status().is_success() {
                let code = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(format!("Serper 返回错误状态 {code}: {body}"));
            }
            let payload: Value = resp
                .json()
                .await
                .map_err(|e| format!("解析 Serper 响应失败: {e}"))?;
            parse_serper_response(&payload, limit)
        }
        "searxng" => {
            let resp = client
                .get(&endpoint)
                .query(&[("q", query), ("format", "json")])
                .send()
                .await
                .map_err(|e| format!("SearXNG 搜索请求失败: {e}"))?;
            if !resp.status().is_success() {
                let code = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(format!("SearXNG 返回错误状态 {code}: {body}"));
            }
            let payload: Value = resp
                .json()
                .await
                .map_err(|e| format!("解析 SearXNG 响应失败: {e}"))?;
            parse_searxng_response(&payload, limit)
        }
        other => {
            return Err(format!(
                "不支持的搜索提供方 {other}，可选 tavily / brave / serper / searxng"
            ));
        }
    };

    Ok(json!({
        "provider": provider,
        "query": query,
        "count": items.len(),
        "results": items,
    }))
}

pub(super) async fn fetch_webpage_impl(
    state: &Arc<McpShared>,
    arguments: &Value,
) -> Result<Value, String> {
    let cfg = web_config(state)?;
    if !cfg.enabled {
        return Err("原生联网工具已在 tools.yaml（web_tools.enabled=false）中关闭".to_string());
    }
    let raw_url = arguments
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| "缺少 url 参数".to_string())?;
    let max_chars = arguments
        .get("max_chars")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_MAX_CHARS as u64)
        .clamp(500, HARD_MAX_CHARS as u64) as usize;
    let save_to_knowledge = arguments
        .get("save_to_knowledge")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut current_url = validate_url_syntax_and_policy(raw_url, &cfg.allowed_domains)?;
    let (mut pinned_host, mut pinned_addrs) = resolve_and_verify_public_dns(&current_url).await?;

    let timeout = Duration::from_secs(cfg.fetch_timeout_seconds.clamp(3, 60));

    let mut resp = None;
    for hop in 0..=MAX_REDIRECTS {
        // 每跳单独绑定已校验公网 IP，消除校验与连接之间的 DNS Rebinding TOCTOU 窗口
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(WORKSINAN_USER_AGENT)
            .resolve_to_addrs(&pinned_host, &pinned_addrs)
            .build()
            .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;
        let r = client
            .get(current_url.clone())
            .header(
                ACCEPT,
                "text/html,application/xhtml+xml,text/plain,text/markdown,application/json;q=0.9,*/*;q=0.5",
            )
            .header(USER_AGENT, WORKSINAN_USER_AGENT)
            .send()
            .await
            .map_err(|e| format!("抓取网页失败: {e}"))?;
        if r.status().is_redirection() {
            if hop == MAX_REDIRECTS {
                return Err("重定向次数过多（超过 5 次）".to_string());
            }
            let loc = r
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| "重定向响应缺少 Location 头".to_string())?;
            let next = current_url
                .join(loc)
                .map_err(|e| format!("解析重定向地址失败: {e}"))?;
            current_url = validate_url_syntax_and_policy(next.as_str(), &cfg.allowed_domains)?;
            let (next_host, next_addrs) = resolve_and_verify_public_dns(&current_url).await?;
            pinned_host = next_host;
            pinned_addrs = next_addrs;
            continue;
        }
        resp = Some(r);
        break;
    }

    let mut resp = resp.ok_or_else(|| "未收到有效 HTTP 响应".to_string())?;
    let status_code = resp.status().as_u16();
    if !resp.status().is_success() {
        return Err(format!("目标网页返回 HTTP {status_code}"));
    }

    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("text/plain")
        .to_string();
    let lower_ct = content_type.to_ascii_lowercase();
    let is_supported = lower_ct.contains("text/html")
        || lower_ct.contains("application/xhtml")
        || lower_ct.contains("text/plain")
        || lower_ct.contains("text/markdown")
        || lower_ct.contains("application/json")
        || lower_ct.contains("application/xml")
        || lower_ct.contains("text/xml");
    if !is_supported {
        return Err(format!("不支持抓取二进制或非文本内容类型: {content_type}"));
    }

    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取网页内容流失败: {e}"))?
    {
        if buf.len() + chunk.len() > MAX_FETCH_BYTES {
            let remain = MAX_FETCH_BYTES.saturating_sub(buf.len());
            buf.extend_from_slice(&chunk[..remain]);
            break;
        }
        buf.extend_from_slice(&chunk);
    }

    let raw_text = String::from_utf8_lossy(&buf).into_owned();
    let (title, cleaned) = if lower_ct.contains("text/html") || lower_ct.contains("xhtml") {
        (extract_html_title(&raw_text), html_to_clean_text(&raw_text))
    } else {
        (None, normalize_blank_lines(&raw_text))
    };

    let (content, truncated) = truncate_chars(&cleaned, max_chars);
    let mut saved_rel_path: Option<String> = None;
    let mut save_error: Option<String> = None;

    if save_to_knowledge && !content.is_empty() {
        match state.cfg.read().map(|b| b.workspace_root.clone()) {
            Ok(root) => match save_fetched_page_to_knowledge(
                state,
                &root,
                current_url.as_str(),
                title.as_deref(),
                &content,
            ) {
                Ok(rel) => saved_rel_path = Some(rel),
                Err(err) => save_error = Some(err),
            },
            Err(_) => save_error = Some("读取工作区路径失败".to_string()),
        }
    }

    Ok(json!({
        "url": current_url.as_str(),
        "status": status_code,
        "contentType": content_type,
        "title": title,
        "truncated": truncated,
        "savedRelPath": saved_rel_path,
        "saveError": save_error,
        "content": content,
    }))
}

fn save_fetched_page_to_knowledge(
    state: &Arc<McpShared>,
    workspace_root: &Path,
    url: &str,
    title: Option<&str>,
    content: &str,
) -> Result<String, String> {
    let raw_title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("web-capture");
    let slug: String = raw_title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&c) {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(40)
        .collect();
    let slug = if slug.is_empty() {
        "page".to_string()
    } else {
        slug
    };
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let rel_path = format!("knowledge/web/{stamp}-{slug}.md");
    let web_dir = workspace_root.join("data").join("knowledge").join("web");
    std::fs::create_dir_all(&web_dir).map_err(|e| format!("创建网页知识库目录失败: {e}"))?;
    let md = format!(
        "# {raw_title}\n\n- 来源：{url}\n- 抓取时间：{}\n\n{content}\n",
        crate::db::now_string()
    );
    workspace::save_document(workspace_root, &rel_path, &md)?;
    if let Ok(conn) = state.db.lock() {
        let _ = workspace::sync_documents(&conn, workspace_root);
    }
    Ok(rel_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_blocks_private_and_loopback_ips() {
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))));
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5))));
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(172, 16, 1, 1))));
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10))));
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))));
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
        assert!(is_blocked_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(!is_blocked_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
        assert!(!is_blocked_ip(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))));
        assert!(is_blocked_hostname("localhost"));
        assert!(is_blocked_hostname("service.internal"));
        assert!(!is_blocked_hostname("api.tavily.com"));
    }

    #[test]
    fn domain_allowlist_matches_exact_and_subdomains() {
        let allow = vec![
            "api.tavily.com".to_string(),
            "*.search.brave.com".to_string(),
        ];
        assert!(is_domain_allowed("api.tavily.com", &allow));
        assert!(is_domain_allowed("api.search.brave.com", &allow));
        assert!(!is_domain_allowed("other.domain.invalid", &allow));
        assert!(is_domain_allowed("any.public.domain", &[]));
    }

    #[test]
    fn html_cleaning_strips_scripts_and_decodes_entities() {
        let html = r#"
        <html>
          <head>
            <title>WorkSinan &amp; MCP</title>
            <style>body { color: red; }</style>
          </head>
          <body>
            <!-- secret comment -->
            <script>alert('xss')</script>
            <h1>主标题</h1>
            <p>第一段 &lt;Rust&gt; &amp; &quot;MCP&quot;</p>
            <div>第二段内容</div>
          </body>
        </html>
        "#;
        assert_eq!(extract_html_title(html).as_deref(), Some("WorkSinan & MCP"));
        let text = html_to_clean_text(html);
        assert!(!text.contains("alert"));
        assert!(!text.contains("color: red"));
        assert!(!text.contains("secret comment"));
        assert!(text.contains("主标题"));
        assert!(text.contains("第一段 <Rust> & \"MCP\""));
        assert!(text.contains("第二段内容"));
    }

    #[test]
    fn html_cleaning_handles_self_closing_svg_and_spaced_close_tags() {
        let html =
            r#"<div>前文</div><svg class="icon" /><script>var x = 1;</script ><p>后文正文</p>"#;
        let text = html_to_clean_text(html);
        assert!(text.contains("前文"));
        assert!(!text.contains("var x"));
        assert!(text.contains("后文正文"));
    }

    #[test]
    fn parses_search_provider_payloads() {
        let tavily = json!({
            "results": [
                { "title": "Item A", "url": "item-a", "content": "Fast", "published_date": "2026-12-01" }
            ]
        });
        let items = parse_tavily_response(&tavily, 5);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Item A");

        let brave = json!({
            "web": { "results": [{ "title": "Item B", "url": "item-b", "description": "Web framework" }] }
        });
        assert_eq!(parse_brave_response(&brave, 5).len(), 1);

        let serper = json!({
            "organic": [{ "title": "Item C", "link": "item-c", "snippet": "Desktop apps" }]
        });
        assert_eq!(parse_serper_response(&serper, 5).len(), 1);

        let searx = json!({
            "results": [{ "title": "Item D", "url": "item-d", "content": "Protocol" }]
        });
        assert_eq!(parse_searxng_response(&searx, 5).len(), 1);
    }
}
