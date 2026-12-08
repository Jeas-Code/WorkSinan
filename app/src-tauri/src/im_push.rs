//! 外部 IM 双向触达（飞书 / 企业微信 / 钉钉 / 自定义 Webhook）：
//! 当任务发起人工澄清、进入待审核或执行失败时，异步向绑定群机器人推送结构化通知，
//! 并提供飞书交互卡片、钉钉/飞书签名与原生回调验签工具，
//! 配合 MCP 服务端的 `/webhook/task/reply` 与 `/webhook/im/{feishu,dingtalk,wecom}`
//! 实现移动端/外部 IM 远程回复与审批。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::attachments::base64_encode;
use crate::config::ImPushConfig;

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unix_timestamp_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// RFC 2104 标准 HMAC-SHA256 实现（零额外 crate，直接复用 sha2）
pub(crate) fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let mut hasher = Sha256::new();
        hasher.update(key);
        let digest = hasher.finalize();
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let outer_hash = outer.finalize();

    let mut out = [0u8; 32];
    out.copy_from_slice(&outer_hash);
    out
}

pub(crate) fn hmac_sha256_base64(key: &[u8], message: &[u8]) -> String {
    let mac = hmac_sha256(key, message);
    base64_encode(&mac)
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        let is_unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 常量时间字符串比较，避免时序侧信道
pub(crate) fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 校验回调时间戳是否在允许的时间窗口内（防止重放攻击，默认 ±300 秒）
pub(crate) fn is_timestamp_within_window(
    ts_str: &str,
    is_millis: bool,
    max_skew_secs: u64,
) -> bool {
    let Ok(parsed) = ts_str.trim().parse::<u64>() else {
        return false;
    };
    let ts_secs = if is_millis { parsed / 1000 } else { parsed };
    let now_secs = unix_timestamp_secs();
    now_secs.abs_diff(ts_secs) <= max_skew_secs
}

/// 校验飞书事件/卡片回调签名：`sha256(timestamp + nonce + encrypt_key + raw_body)`
pub(crate) fn verify_feishu_signature(
    timestamp: &str,
    nonce: &str,
    encrypt_key: &str,
    raw_body: &[u8],
    provided_signature: &str,
) -> bool {
    let mut payload =
        Vec::with_capacity(timestamp.len() + nonce.len() + encrypt_key.len() + raw_body.len());
    payload.extend_from_slice(timestamp.as_bytes());
    payload.extend_from_slice(nonce.as_bytes());
    payload.extend_from_slice(encrypt_key.as_bytes());
    payload.extend_from_slice(raw_body);
    let expected = sha256_hex(&payload);
    constant_time_eq(&expected, provided_signature.trim())
}

/// 校验钉钉机器人/卡片回调签名：`Base64(HMAC-SHA256(secret, "{timestamp}\n{secret}"))`
pub(crate) fn verify_dingtalk_signature(
    timestamp: &str,
    secret: &str,
    provided_sign: &str,
) -> bool {
    let string_to_sign = format!("{timestamp}\n{secret}");
    let expected = hmac_sha256_base64(secret.as_bytes(), string_to_sign.as_bytes());
    constant_time_eq(&expected, provided_sign.trim())
}

/// 从通知正文提取形如 `任务ID: xxx` 或 `[task_id:xxx]` 的任务 ID，用于生成交互卡片按钮
pub(crate) fn extract_task_id_from_text(text: &str) -> Option<String> {
    for prefix in ["任务ID:", "任务ID：", "task_id:", "taskId:"] {
        if let Some(pos) = text.find(prefix) {
            let rest = text[pos + prefix.len()..].trim_start();
            let id: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if !id.is_empty() {
                return Some(id);
            }
        }
    }
    None
}

/// 解析外部 IM 文本指令，如：
/// - `批准 <task_id> [备注]` / `approve <task_id> [note]`
/// - `驳回 <task_id> [原因]` / `reject <task_id> [note]`
/// - `回复 <task_id> <澄清内容>` / `clarify <task_id> <answer>`
pub(crate) fn parse_im_text_command(text: &str) -> Option<(String, String, String)> {
    let cleaned = text.trim();
    if cleaned.is_empty() {
        return None;
    }
    let mut parts = cleaned.split_whitespace();
    let first = parts.next()?;
    let cmd = if first.starts_with('@') {
        parts.next()?
    } else {
        first
    };
    let action = match cmd.to_lowercase().as_str() {
        "批准" | "通过" | "同意" | "approve" => "approve",
        "驳回" | "打回" | "拒绝" | "reject" => "reject",
        "回复" | "澄清" | "clarify" | "reply" => "clarify",
        _ => return None,
    };
    let task_id = parts.next()?.trim().to_string();
    if task_id.is_empty() {
        return None;
    }
    let note = parts.collect::<Vec<_>>().join(" ");
    Some((task_id, action.to_string(), note))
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
    let task_id_opt = extract_task_id_from_text(body);
    let has_public_callback = cfg
        .public_callback_url
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let secret = cfg
        .secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match cfg.provider.as_str() {
        "feishu" => {
            let mut elements = vec![json!({
                "tag": "markdown",
                "content": body
            })];

            if let (Some(tid), true) = (task_id_opt.as_deref(), has_public_callback) {
                elements.push(json!({
                    "tag": "action",
                    "actions": [
                        {
                            "tag": "button",
                            "text": { "tag": "plain_text", "content": "通过审核" },
                            "type": "primary",
                            "value": { "task_id": tid, "action": "approve", "note": "飞书卡片审批通过" }
                        },
                        {
                            "tag": "button",
                            "text": { "tag": "plain_text", "content": "打回重做" },
                            "type": "danger",
                            "value": { "task_id": tid, "action": "reject", "note": "飞书卡片打回重做" }
                        }
                    ]
                }));
            }

            let header_template = if title.contains("失败") || title.contains("超限") {
                "red"
            } else if title.contains("澄清") {
                "orange"
            } else {
                "indigo"
            };

            let mut payload = json!({
                "msg_type": "interactive",
                "card": {
                    "config": { "wide_screen_mode": true },
                    "header": {
                        "title": { "tag": "plain_text", "content": format!("WorkSinan · {title}") },
                        "template": header_template
                    },
                    "elements": elements
                }
            });

            if let Some(sec) = secret {
                let ts = unix_timestamp_secs().to_string();
                let key = format!("{ts}\n{sec}");
                let sign = hmac_sha256_base64(key.as_bytes(), b"");
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("timestamp".to_string(), json!(ts));
                    obj.insert("sign".to_string(), json!(sign));
                }
            }
            (base_url, payload)
        }
        "dingtalk" => {
            let url = if let Some(sec) = secret {
                let ts = unix_timestamp_millis().to_string();
                let string_to_sign = format!("{ts}\n{sec}");
                let sign = hmac_sha256_base64(sec.as_bytes(), string_to_sign.as_bytes());
                let sep = if base_url.contains('?') { '&' } else { '?' };
                format!(
                    "{base_url}{sep}timestamp={ts}&sign={}",
                    percent_encode_query(&sign)
                )
            } else {
                base_url
            };

            let extra_hint = match (task_id_opt.as_deref(), has_public_callback) {
                (Some(tid), true) => format!(
                    "\n\n---\n远程操作指令：`批准 {tid}` / `驳回 {tid} 原因` / `回复 {tid} 内容`"
                ),
                _ => String::new(),
            };

            (
                url,
                json!({
                    "msgtype": "markdown",
                    "markdown": {
                        "title": format!("WorkSinan · {title}"),
                        "text": format!("### WorkSinan · {title}\n\n{body}{extra_hint}")
                    }
                }),
            )
        }
        "wecom" => {
            let extra_hint = match (task_id_opt.as_deref(), has_public_callback) {
                (Some(tid), true) => {
                    format!("\n> 远程指令：`批准 {tid}` / `驳回 {tid} 原因` / `回复 {tid} 内容`")
                }
                _ => String::new(),
            };
            (
                base_url,
                json!({
                    "msgtype": "markdown",
                    "markdown": {
                        "content": format!("### WorkSinan · {title}\n> {body}{extra_hint}")
                    }
                }),
            )
        }
        _ => (
            base_url,
            json!({
                "source": "WorkSinan",
                "title": title,
                "body": body,
                "taskId": task_id_opt,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feishu_signature_verification_matches_spec() {
        let ts = "1700000000";
        let nonce = "abc123";
        let key = "encrypt_key_demo";
        let body = br#"{"type":"url_verification","challenge":"hello"}"#;
        let mut concat = Vec::new();
        concat.extend_from_slice(ts.as_bytes());
        concat.extend_from_slice(nonce.as_bytes());
        concat.extend_from_slice(key.as_bytes());
        concat.extend_from_slice(body);
        let sig = sha256_hex(&concat);
        assert!(verify_feishu_signature(ts, nonce, key, body, &sig));
        assert!(!verify_feishu_signature(ts, nonce, key, body, "bad_sig"));
    }

    #[test]
    fn dingtalk_signature_verification_round_trips() {
        let ts = "1700000000000";
        let secret = "SEC_demo_secret";
        let expected = hmac_sha256_base64(secret.as_bytes(), format!("{ts}\n{secret}").as_bytes());
        assert!(verify_dingtalk_signature(ts, secret, &expected));
        assert!(!verify_dingtalk_signature(ts, secret, "invalid"));
    }

    #[test]
    fn parses_im_text_commands_with_optional_mention() {
        assert_eq!(
            parse_im_text_command("批准 task-01 没问题"),
            Some((
                "task-01".to_string(),
                "approve".to_string(),
                "没问题".to_string()
            ))
        );
        assert_eq!(
            parse_im_text_command("@WorkSinan 驳回 task-02 补充单元测试"),
            Some((
                "task-02".to_string(),
                "reject".to_string(),
                "补充单元测试".to_string()
            ))
        );
        assert_eq!(
            parse_im_text_command("回复 task-03 请优先兼容 macOS"),
            Some((
                "task-03".to_string(),
                "clarify".to_string(),
                "请优先兼容 macOS".to_string()
            ))
        );
        assert_eq!(parse_im_text_command("你好"), None);
    }

    #[test]
    fn feishu_interactive_card_includes_buttons_when_callback_configured() {
        let cfg = ImPushConfig {
            enabled: true,
            provider: "feishu".to_string(),
            webhook_url: "https://open.feishu.cn/open-apis/bot/v2/hook/demo".to_string(),
            secret: Some("sec_123".to_string()),
            public_callback_url: Some("https://demo.trycloudflare.com".to_string()),
            ..Default::default()
        };
        let (_url, payload) = build_webhook_request(
            &cfg,
            "任务待审核",
            "任务「发布前检查」已完成\n任务ID: task-99",
        );
        assert_eq!(payload["msg_type"], "interactive");
        assert!(payload.get("sign").is_some());
        assert_eq!(payload["card"]["elements"].as_array().unwrap().len(), 2);
    }
}
