//! 外部 IM 双向触达（飞书 / 企业微信 / 钉钉 / 自定义 Webhook）：
//! 当任务发起人工澄清、进入待审核或执行失败时，异步向绑定群机器人推送结构化通知，
//! 配合 MCP 服务端的 `POST /webhook/task/reply` 实现移动端/外部 IM 远程回复与审批。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::config::ImPushConfig;

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 根据通知标题判断是否命中用户配置的外部 IM 推送开关
pub(crate) fn should_push_notification(cfg: &ImPushConfig, title: &str) -> bool {
    if !cfg.enabled || cfg.webhook_url.trim().is_empty() {
        return false;
    }
    if title.contains("澄清") {
        return cfg.notify_on_clarification;
    }
    if title.contains("待审核")
        || title.contains("执行完成")
        || title.contains("等待审核")
        || title.contains("已完成")
    {
        return cfg.notify_on_waiting_review;
    }
    if title.contains("失败") || title.contains("超限") {
        return cfg.notify_on_failed;
    }
    false
}

/// 构造目标 IM 平台的目标 URL 与请求 JSON 体
pub(crate) fn build_webhook_request(
    cfg: &ImPushConfig,
    title: &str,
    body: &str,
) -> (String, Value) {
    let base_url = cfg.webhook_url.trim().to_string();
    let content_text = format!("[WorkSinan] {title}\n{body}");

    match cfg.provider.as_str() {
        "feishu" => (
            base_url,
            json!({
                "msg_type": "text",
                "content": { "text": content_text }
            }),
        ),
        "dingtalk" => (
            base_url,
            json!({
                "msgtype": "markdown",
                "markdown": {
                    "title": format!("WorkSinan · {title}"),
                    "text": format!("### WorkSinan · {title}\n\n{body}")
                }
            }),
        ),
        "wecom" => (
            base_url,
            json!({
                "msgtype": "markdown",
                "markdown": {
                    "content": format!("### WorkSinan · {title}\n> {body}")
                }
            }),
        ),
        _ => (
            base_url,
            json!({
                "source": "WorkSinan",
                "title": title,
                "body": body,
                "timestamp": unix_timestamp_secs()
            }),
        ),
    }
}

pub(crate) async fn send_im_push(
    cfg: &ImPushConfig,
    title: &str,
    body: &str,
) -> Result<(), String> {
    if cfg.webhook_url.trim().is_empty() {
        return Err("外部 IM Webhook 地址不能为空".to_string());
    }
    let (url, payload) = build_webhook_request(cfg, title, body);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("发送 IM 推送失败: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("IM 接口返回 HTTP {status}: {text}"));
    }
    if let Ok(v) = serde_json::from_str::<Value>(&text) {
        let code = v
            .get("errcode")
            .or_else(|| v.get("code"))
            .or_else(|| v.get("StatusCode"))
            .and_then(Value::as_i64);
        if let Some(c) = code {
            if c != 0 {
                let msg = v
                    .get("errmsg")
                    .or_else(|| v.get("msg"))
                    .or_else(|| v.get("StatusMessage"))
                    .and_then(Value::as_str)
                    .unwrap_or(&text);
                return Err(format!("IM 接口返回业务错误 ({c}): {msg}"));
            }
        }
    }
    Ok(())
}
