//! 用户明确确认后才写入另一项目，转发仅复制一条文字消息。
use super::{source, ChatTopic};
use crate::db::{self, ChatMessage};
use rusqlite::Connection;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recipient {
    name: String,
    handle: String,
    permission: String,
    engine: String,
    tools: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub receipt: String,
    pub text: String,
    removed_lines: usize,
    source_project: String,
    source_topic: String,
    target_project: String,
    target_group: String,
    target_topic: String,
    mode: String,
    all_employees: bool,
    recipients: Vec<Recipient>,
}

struct Ticket {
    issued: Instant,
    message: String,
    group: String,
    topic: String,
    version: Vec<u8>,
}

const TTL: Duration = Duration::from_secs(300);

fn tickets() -> &'static Mutex<HashMap<String, Ticket>> {
    static STORE: OnceLock<Mutex<HashMap<String, Ticket>>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

fn plain_text(msg: &ChatMessage) -> Result<(String, usize), String> {
    let mut removed = 0;
    let mut lines = Vec::new();
    for line in msg.content.lines() {
        let lower = line.to_lowercase();
        // 路径可包含空格。整行移除，避免截断后保留目录、链接或附件名。
        if line.contains(['/', '\\'])
            || lower.contains("](")
            || lower.contains("file:")
            || lower.contains("data:")
            || lower.contains("www.")
            || lower.contains("mailto:")
            || lower.contains("worksinan:")
            || lower.contains("task:")
            || lower.contains("] [")
            || lower.contains("][")
            || lower.contains("![")
            || lower.contains("](<")
            || lower.contains("] (")
            || lower.contains("]:")
            || msg
                .attachments
                .iter()
                .any(|a| !a.name.is_empty() && lower.contains(&a.name.to_lowercase()))
            || msg.linked_task_ids.iter().any(|id| {
                !id.is_empty()
                    && lower.contains(&id.chars().take(8).collect::<String>().to_lowercase())
            })
            || line
                .as_bytes()
                .windows(36)
                .any(|s| uuid::Uuid::try_parse_ascii(s).is_ok())
        {
            removed += 1;
            continue;
        }
        lines.push(line.replace('@', "＠"));
    }
    let text = lines.join("\n").trim().to_owned();
    if text.is_empty() {
        return Err("该消息没有可转发的纯文字。含目录、附件名或链接的行已排除。".into());
    }
    Ok((text, removed))
}

fn snapshot(
    c: &Connection,
    message: &str,
    group: &str,
    topic: &str,
) -> Result<(Preview, Vec<u8>), String> {
    let msg = db::get_chat_message(c, message)?.ok_or("原消息已删除")?;
    if msg.status != "done" || msg.content.trim().is_empty() {
        return Err("只能转发已完成的文字消息".into());
    }
    let origin =
        source(c, &msg.group_id, msg.topic_id.as_deref())?.ok_or("请从项目话题选择消息")?;
    let target: ChatTopic = source(c, group, Some(topic))?.ok_or("请选择目标话题")?;
    if origin.project_id == target.project_id {
        return Err("请选择其他项目的话题".into());
    }
    let dest = db::get_chat_group(c, group)?.ok_or("目标群已删除")?;
    let mode: String = c
        .query_row(
            "SELECT mode FROM projects WHERE id=?1 AND archived=0",
            [&target.project_id],
            |r| r.get(0),
        )
        .map_err(|_| "目标项目不可用")?;
    let mut members = db::list_employees(c, true)?;
    members
        .retain(|e| e.enabled && (dest.member_ids.is_empty() || dest.member_ids.contains(&e.id)));
    members.sort_by(|a, b| a.id.cmp(&b.id));
    let (text, removed_lines) = plain_text(&msg)?;
    let version = Sha256::digest(
        serde_json::to_vec(&(
            c.path(),
            &msg,
            &origin,
            &target,
            &dest.name,
            &dest.member_ids,
            dest.context_message_limit,
            &members,
            &mode,
            &text,
        ))
        .map_err(|e| e.to_string())?,
    )
    .to_vec();
    let recipients = members
        .into_iter()
        .map(|e| Recipient {
            name: e.name,
            handle: e.handle,
            permission: e.permission_level,
            engine: e.runtime_mode,
            tools: e.allowed_mcp_tools,
        })
        .collect();
    Ok((
        Preview {
            receipt: String::new(),
            text,
            removed_lines,
            source_project: origin.project_name,
            source_topic: origin.name,
            target_project: target.project_name,
            target_group: dest.name,
            target_topic: target.name,
            mode,
            all_employees: dest.member_ids.is_empty(),
            recipients,
        },
        version,
    ))
}

pub fn preview(c: &Connection, message: &str, group: &str, topic: &str) -> Result<Preview, String> {
    let (mut preview, version) = snapshot(c, message, group, topic)?;
    let mut store = tickets().lock().map_err(|_| "预览不可用")?;
    store.retain(|_, ticket| ticket.issued.elapsed() < TTL);
    if store.len() >= 128 {
        return Err("预览请求过多，请稍后重试".into());
    }
    preview.receipt = uuid::Uuid::new_v4().to_string();
    store.insert(
        preview.receipt.clone(),
        Ticket {
            issued: Instant::now(),
            message: message.into(),
            group: group.into(),
            topic: topic.into(),
            version,
        },
    );
    Ok(preview)
}

pub fn confirm(c: &Connection, receipt: &str, confirmed: bool) -> Result<ChatMessage, String> {
    if !confirmed {
        return Err("请先确认共享内容与目标权限".into());
    }
    let ticket = tickets()
        .lock()
        .map_err(|_| "预览不可用")?
        .remove(receipt)
        .ok_or("预览已失效或已发送，请重新核对")?;
    if ticket.issued.elapsed() >= TTL {
        return Err("预览已过期，请重新核对".into());
    }
    let tx = c.unchecked_transaction().map_err(|e| e.to_string())?;
    let (check, version) = snapshot(&tx, &ticket.message, &ticket.group, &ticket.topic)?;
    if version != ticket.version {
        return Err("原消息、话题或接收权限已变化，请重新预览".into());
    }
    let now = db::now_string();
    let msg = ChatMessage {
        id: uuid::Uuid::new_v4().to_string(),
        group_id: ticket.group,
        topic_id: Some(ticket.topic),
        sender_type: "user".into(),
        sender_id: "user".into(),
        content: check.text,
        mentions: vec![],
        reply_to_id: None,
        linked_task_ids: vec![],
        tool_calls_log: vec![],
        attachments: vec![],
        status: "done".into(),
        created_at: now.clone(),
        updated_at: now,
    };
    db::insert_chat_message(&tx, &msg)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(msg)
}
