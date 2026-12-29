use std::collections::HashMap;

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::attachments::{self, AttachmentInput};
use crate::chat_orchestrator::{self, RelayContext};
use crate::db::{self, ChatGroup, ChatGroupInput, ChatMessage, Document};
use crate::{workspace, AppState};

use super::task_root;
use crate::db::chat_topics::{self, ChatTopic};

#[tauri::command]
pub fn preview_chat_forward(
    state: State<'_, AppState>,
    message_id: String,
    group_id: String,
    topic_id: String,
) -> Result<chat_topics::forward::Preview, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    chat_topics::forward::preview(&conn, &message_id, &group_id, &topic_id)
}

#[tauri::command]
pub fn confirm_chat_forward(
    app: AppHandle,
    state: State<'_, AppState>,
    receipt: String,
    confirmed: bool,
) -> Result<ChatMessage, String> {
    let msg = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        chat_topics::forward::confirm(&conn, &receipt, confirmed)?
    };
    let _ = app.emit("chat-message-created", &msg);
    Ok(msg)
}

#[tauri::command]
pub fn list_chat_topics(
    state: State<'_, AppState>,
    group_id: String,
) -> Result<Vec<ChatTopic>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    chat_topics::list(&conn, &group_id)
}

#[tauri::command]
pub fn create_chat_topic(
    app: AppHandle,
    state: State<'_, AppState>,
    group_id: String,
    project_id: String,
    name: String,
) -> Result<ChatTopic, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let t = chat_topics::create(&conn, &group_id, &project_id, &name, None)?;
    let _ = app.emit("chat-topics-changed", json!({"groupId":group_id}));
    Ok(t)
}

#[tauri::command]
pub fn set_chat_topic_archived(
    app: AppHandle,
    state: State<'_, AppState>,
    group_id: String,
    topic_id: String,
    archived: bool,
) -> Result<(), String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    chat_topics::archive(&conn, &group_id, &topic_id, archived)?;
    let _ = app.emit("chat-topics-changed", json!({"groupId":group_id}));
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendChatMessageResult {
    pub user_message: ChatMessage,
    pub triggered_employee_ids: Vec<String>,
}

#[tauri::command]
pub fn list_chat_groups(state: State<'_, AppState>) -> Result<Vec<ChatGroup>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_chat_groups(&conn)
}

#[tauri::command]
pub fn create_chat_group(
    app: AppHandle,
    state: State<'_, AppState>,
    input: ChatGroupInput,
) -> Result<ChatGroup, String> {
    let created = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::insert_chat_group(&conn, &input)?
    };
    let _ = app.emit(
        "chat-groups-changed",
        json!({ "reason": "created", "groupId": created.id }),
    );
    Ok(created)
}

#[tauri::command]
pub fn update_chat_group(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    input: ChatGroupInput,
) -> Result<ChatGroup, String> {
    let updated = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::update_chat_group(&conn, &id, &input)?
    };
    let _ = app.emit(
        "chat-groups-changed",
        json!({ "reason": "updated", "groupId": updated.id }),
    );
    Ok(updated)
}

/// 清理群聊单条消息对应的磁盘附件与运行日志目录（静默忽略不存在的目录）
fn cleanup_chat_message_files(root: &std::path::Path, group_id: &str, message_ids: &[String]) {
    for id in message_ids {
        let att_dir = root
            .join("data")
            .join("attachments")
            .join(format!("chat-{id}"));
        let _ = std::fs::remove_dir_all(&att_dir);
        let run_dir = chat_orchestrator::chat_run_dir(root, group_id, id);
        let _ = std::fs::remove_dir_all(&run_dir);
    }
}

/// 清理整个群组下的附件目录与运行日志目录
fn cleanup_chat_group_files(root: &std::path::Path, group_id: &str, att_msg_ids: &[String]) {
    for id in att_msg_ids {
        let att_dir = root
            .join("data")
            .join("attachments")
            .join(format!("chat-{id}"));
        let _ = std::fs::remove_dir_all(&att_dir);
    }
    let group_out_dir = root.join("outputs").join("chat").join(group_id);
    let _ = std::fs::remove_dir_all(&group_out_dir);
}

/// 中止指定群组内全部正在执行的回复与排队接力（清空群聊 / 删除群组前调用）
fn abort_group_running_work(
    app: &AppHandle,
    state: &State<'_, AppState>,
    group_id: &str,
) -> Result<(), String> {
    chat_orchestrator::cancel_group_relays(group_id);
    let running_ids = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::list_running_replies_in_group(&conn, group_id)?
    };
    for reply_id in &running_ids {
        let _ = chat_orchestrator::abort_chat_message(&state.db, &state.running, reply_id);
    }
    if !running_ids.is_empty() {
        let _ = app.emit(
            "tasks-changed",
            json!({ "reason": "chat-group-abort", "groupId": group_id }),
        );
    }
    Ok(())
}

#[tauri::command]
pub fn delete_chat_group(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        if !chat_topics::list(&conn, &id)?.is_empty() {
            return Err("本群含项目话题，请保留群组以便查阅项目记录".into());
        }
    }
    abort_group_running_work(&app, &state, &id)?;
    let att_msg_ids = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let ids = db::list_group_attachment_message_ids(&conn, &id).unwrap_or_default();
        db::delete_chat_group(&conn, &id)?;
        ids
    };
    if let Ok(root) = task_root(&state) {
        cleanup_chat_group_files(&root, &id, &att_msg_ids);
    }
    let _ = app.emit(
        "chat-groups-changed",
        json!({ "reason": "deleted", "groupId": id }),
    );
    Ok(())
}

#[tauri::command]
pub fn list_chat_messages(
    state: State<'_, AppState>,
    group_id: String,
    limit: Option<i64>,
    topic_id: Option<String>,
) -> Result<Vec<ChatMessage>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_topic_messages(&conn, &group_id, topic_id.as_deref(), limit.unwrap_or(100))
}

#[tauri::command]
pub fn send_chat_message(
    app: AppHandle,
    state: State<'_, AppState>,
    group_id: String,
    content: String,
    attachments: Option<Vec<AttachmentInput>>,
    topic_id: Option<String>,
) -> Result<SendChatMessageResult, String> {
    let text = content.trim().to_string();
    let raw_attachments = attachments.unwrap_or_default();
    if text.is_empty() && raw_attachments.is_empty() {
        return Err("消息内容与附件不能同时为空".to_string());
    }

    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        chat_topics::source(&conn, &group_id, topic_id.as_deref())?;
    }
    let msg_id = uuid::Uuid::new_v4().to_string();
    let saved_attachments = if raw_attachments.is_empty() {
        Vec::new()
    } else {
        let root = task_root(&state)?;
        let bucket = format!("chat-{msg_id}");
        let (list, _) = attachments::add_attachments(&root, &bucket, &[], raw_attachments)?;
        list
    };

    let (group, targets, user_message) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let group = db::get_chat_group(&conn, &group_id)?
            .ok_or_else(|| format!("聊天群组不存在: {group_id}"))?;
        let all_employees = db::list_employees(&conn, true)?;
        let members: Vec<db::DigitalEmployee> = if group.member_ids.is_empty() {
            all_employees
        } else {
            all_employees
                .into_iter()
                .filter(|e| group.member_ids.iter().any(|id| id == &e.id))
                .collect()
        };
        let targets = chat_orchestrator::parse_mentions(&text, &members);
        let mention_ids: Vec<String> = targets.iter().map(|e| e.id.clone()).collect();
        let now = db::now_string();
        let user_msg = ChatMessage {
            topic_id,
            id: msg_id,
            group_id: group.id.clone(),
            sender_type: "user".to_string(),
            sender_id: "user".to_string(),
            content: text,
            mentions: mention_ids,
            reply_to_id: None,
            linked_task_ids: Vec::new(),
            tool_calls_log: Vec::new(),
            attachments: saved_attachments,
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        db::insert_chat_message(&conn, &user_msg)?;
        (group, targets, user_msg)
    };

    let _ = app.emit("chat-message-created", &user_message);
    let triggered_employee_ids: Vec<String> = targets.iter().map(|e| e.id.clone()).collect();

    if !targets.is_empty() {
        chat_orchestrator::spawn_group_relay(RelayContext {
            app: app.clone(),
            db: state.db.clone(),
            cfg: state.config.clone(),
            running: state.running.clone(),
            group,
            user_message: user_message.clone(),
            targets,
            a2a: None,
        });
    }

    Ok(SendChatMessageResult {
        user_message,
        triggered_employee_ids,
    })
}

#[tauri::command]
pub fn abort_chat_message(
    app: AppHandle,
    state: State<'_, AppState>,
    message_id: String,
) -> Result<Option<ChatMessage>, String> {
    let updated = chat_orchestrator::abort_chat_message(&state.db, &state.running, &message_id)?;
    if let Some(ref msg) = updated {
        let _ = app.emit("chat-message-updated", msg);
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "chat-abort", "messageId": message_id }),
    );
    Ok(updated)
}

/// 取消一条正在排队等待群串行锁的用户消息接力
#[tauri::command]
pub fn cancel_queued_chat_message(
    app: AppHandle,
    group_id: String,
    message_id: String,
) -> Result<(), String> {
    chat_orchestrator::cancel_user_message_relay(&message_id);
    let _ = app.emit(
        "chat-message-queued",
        json!({ "groupId": group_id, "messageId": message_id, "queued": false }),
    );
    Ok(())
}

/// 中止某条用户消息下仍在执行的员工回复及其排队中的接力（删除 / 重新编辑前调用），并推送状态更新。
fn abort_replies_for_message(
    app: &AppHandle,
    state: &State<'_, AppState>,
    message_id: &str,
) -> Result<(), String> {
    chat_orchestrator::cancel_user_message_relay(message_id);
    let running_ids = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::list_running_replies(&conn, message_id)?
    };
    for reply_id in &running_ids {
        if let Ok(Some(updated)) =
            chat_orchestrator::abort_chat_message(&state.db, &state.running, reply_id)
        {
            let _ = app.emit("chat-message-updated", &updated);
        }
    }
    if !running_ids.is_empty() {
        let _ = app.emit(
            "tasks-changed",
            json!({ "reason": "chat-abort", "messageId": message_id }),
        );
    }
    Ok(())
}

/// 删除一条用户消息及其全部直接回复；正在执行或排队中的回复会先被中止。
#[tauri::command]
pub fn delete_chat_message(
    app: AppHandle,
    state: State<'_, AppState>,
    message_id: String,
) -> Result<(), String> {
    let msg = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let item = db::get_chat_message(&conn, &message_id)?;
        if let Some(msg) = &item {
            chat_topics::source(&conn, &msg.group_id, msg.topic_id.as_deref())?;
        }
        item
    };
    let Some(msg) = msg else {
        return Ok(());
    };
    if msg.sender_type != "user" {
        return Err("只能删除自己发送的消息".to_string());
    }
    abort_replies_for_message(&app, &state, &message_id)?;
    let deleted = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_chat_message_thread(&conn, &msg.group_id, &message_id)?
    };
    if let Ok(root) = task_root(&state) {
        cleanup_chat_message_files(&root, &msg.group_id, &deleted);
    }
    for id in deleted {
        let _ = app.emit(
            "chat-message-deleted",
            json!({ "groupId": msg.group_id, "messageId": id }),
        );
    }
    Ok(())
}

/// 重新编辑一条已发送的用户指令：更新正文、中止并移除旧回复，再按新正文重新触发被 @ 的员工。
#[tauri::command]
pub fn edit_chat_message(
    app: AppHandle,
    state: State<'_, AppState>,
    group_id: String,
    message_id: String,
    content: String,
) -> Result<ChatMessage, String> {
    let text = content.trim().to_string();
    if text.is_empty() {
        return Err("消息内容不能为空".to_string());
    }

    let existing = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let msg = db::get_chat_message(&conn, &message_id)?
            .ok_or_else(|| format!("聊天消息不存在: {message_id}"))?;
        if msg.group_id != group_id {
            return Err("消息不属于当前聊天群组".to_string());
        }
        chat_topics::source(&conn, &msg.group_id, msg.topic_id.as_deref())?;
        if msg.sender_type != "user" {
            return Err("只能重新编辑自己发送的消息".to_string());
        }
        msg
    };

    abort_replies_for_message(&app, &state, &message_id)?;
    let removed_replies = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_chat_replies(&conn, &group_id, &message_id)?
    };
    if let Ok(root) = task_root(&state) {
        for id in &removed_replies {
            let run_dir = chat_orchestrator::chat_run_dir(&root, &group_id, id);
            let _ = std::fs::remove_dir_all(&run_dir);
        }
    }
    for id in removed_replies {
        let _ = app.emit(
            "chat-message-deleted",
            json!({ "groupId": group_id, "messageId": id }),
        );
    }

    let (group, targets, user_message) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let group = db::get_chat_group(&conn, &group_id)?
            .ok_or_else(|| format!("聊天群组不存在: {group_id}"))?;
        let all_employees = db::list_employees(&conn, true)?;
        let members: Vec<db::DigitalEmployee> = if group.member_ids.is_empty() {
            all_employees
        } else {
            all_employees
                .into_iter()
                .filter(|e| group.member_ids.iter().any(|id| id == &e.id))
                .collect()
        };
        let targets = chat_orchestrator::parse_mentions(&text, &members);
        let mention_ids: Vec<String> = targets.iter().map(|e| e.id.clone()).collect();
        chat_topics::source(&conn, &group_id, existing.topic_id.as_deref())?;
        let updated = db::update_chat_message_content(&conn, &existing.id, &text, &mention_ids)?
            .ok_or_else(|| "更新消息失败".to_string())?;
        (group, targets, updated)
    };

    let _ = app.emit("chat-message-updated", &user_message);

    if !targets.is_empty() {
        chat_orchestrator::spawn_group_relay(RelayContext {
            app: app.clone(),
            db: state.db.clone(),
            cfg: state.config.clone(),
            running: state.running.clone(),
            group,
            user_message: user_message.clone(),
            targets,
            a2a: None,
        });
    }

    Ok(user_message)
}

#[tauri::command]
pub fn clear_chat_messages(
    app: AppHandle,
    state: State<'_, AppState>,
    group_id: String,
    topic_id: Option<String>,
) -> Result<i64, String> {
    let ids = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        chat_topics::source(&conn, &group_id, topic_id.as_deref())?;
        let mut query = conn
            .prepare("SELECT id FROM chat_messages WHERE group_id=?1 AND topic_id IS ?2")
            .map_err(|e| e.to_string())?;
        let ids = query
            .query_map(rusqlite::params![group_id, topic_id], |r| {
                r.get::<_, String>(0)
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        drop(query);
        if conn.query_row("SELECT EXISTS(SELECT 1 FROM chat_messages WHERE group_id=?1 AND topic_id IS ?2 AND status IN ('running','streaming'))",
            rusqlite::params![group_id,topic_id],|r|r.get::<_,bool>(0)).map_err(|e|e.to_string())? {
            return Err("请先中止当前话题运行中的回复".into())
        }
        for id in &ids {
            chat_orchestrator::cancel_user_message_relay(id);
        }
        conn.execute(
            "DELETE FROM chat_messages WHERE group_id=?1 AND topic_id IS ?2",
            rusqlite::params![group_id, topic_id],
        )
        .map_err(|e| e.to_string())?;
        ids
    };
    if let Ok(root) = task_root(&state) {
        cleanup_chat_message_files(&root, &group_id, &ids);
    }
    let deleted = ids.len() as i64;
    let _ = app.emit(
        "chat-messages-cleared",
        json!({"groupId":group_id,"topicId":topic_id,"deleted":deleted}),
    );
    Ok(deleted)
}

#[tauri::command]
pub async fn get_chat_message_log(
    state: State<'_, AppState>,
    group_id: String,
    message_id: String,
) -> Result<String, String> {
    let root = task_root(&state)?;
    tauri::async_runtime::spawn_blocking(move || {
        Ok(chat_orchestrator::read_chat_message_log(
            &root,
            &group_id,
            &message_id,
        ))
    })
    .await
    .map_err(|e| format!("读取运行日志失败: {e}"))?
}

/// 读取群聊消息中的单个附件内容（图片返回 data URL，文本返回原文）供前端预览
#[tauri::command]
pub async fn read_chat_attachment(
    state: State<'_, AppState>,
    message_id: String,
    attachment_id: String,
) -> Result<String, String> {
    let root = task_root(&state)?;
    let db_handle = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let attachment = {
            let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
            let msg = db::get_chat_message(&conn, &message_id)?
                .ok_or_else(|| format!("群聊消息不存在: {message_id}"))?;
            msg.attachments
                .into_iter()
                .find(|item| item.id == attachment_id)
                .ok_or_else(|| "附件不存在".to_string())?
        };
        attachments::read_attachment(&root, &attachment)
    })
    .await
    .map_err(|e| format!("读取群聊附件失败: {e}"))?
}

fn save_chat_to_knowledge_inner(
    db_handle: &std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>,
    root: &std::path::Path,
    group_id: &str,
    topic_id: Option<&str>,
    title: &str,
    message_ids: Option<Vec<String>>,
    tags: Option<Vec<String>>,
) -> Result<Document, String> {
    let title = title.trim().to_string();
    if title.is_empty() {
        return Err("知识库文档标题不能为空".to_string());
    }
    let (group, selected_messages, emp_map) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        let group = db::get_chat_group(&conn, group_id)?
            .ok_or_else(|| format!("聊天群组不存在: {group_id}"))?;
        let picked: Vec<ChatMessage> = match message_ids {
            Some(ids) if !ids.is_empty() => {
                // 直接按 ID 精确查询，避免群聊超过 200 条时历史消息被截断导致沉淀失败
                let mut seen = std::collections::HashSet::new();
                let mut msgs = Vec::new();
                for id in ids {
                    let trimmed = id.trim();
                    if trimmed.is_empty() || !seen.insert(trimmed.to_string()) {
                        continue;
                    }
                    if let Some(m) = db::get_chat_message(&conn, trimmed)? {
                        if m.group_id == group_id && m.topic_id.as_deref() == topic_id {
                            msgs.push(m);
                        }
                    }
                }
                msgs.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                msgs
            }
            _ => {
                let keep = group.context_message_limit.clamp(1, 100);
                db::list_topic_messages(&conn, group_id, topic_id, keep)?
            }
        };
        if picked.is_empty() {
            return Err("当前没有可沉淀的群聊消息".to_string());
        }
        let emps = db::list_employees(&conn, false)?;
        let map: HashMap<String, db::DigitalEmployee> =
            emps.into_iter().map(|e| (e.id.clone(), e)).collect();
        (group, picked, map)
    };

    let mut doc_tags: Vec<String> = tags
        .unwrap_or_default()
        .into_iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    if doc_tags.is_empty() {
        doc_tags.push("群聊沉淀".to_string());
    }

    let mut body = String::new();
    body.push_str(&format!("> 来源群组：{}\n", group.name));
    if let Some(ref dir) = group.default_work_dir {
        body.push_str(&format!("> 关联目录：`{dir}`\n"));
    }
    body.push_str(&format!(
        "> 沉淀时间：{}（共 {} 条记录）\n\n",
        db::now_string(),
        selected_messages.len()
    ));

    for msg in &selected_messages {
        let speaker = if msg.sender_type == "user" {
            "用户".to_string()
        } else if let Some(emp) = emp_map.get(&msg.sender_id) {
            format!("{}（@{} · {}）", emp.name, emp.handle, emp.role)
        } else {
            "数字员工".to_string()
        };
        body.push_str(&format!("## {} · {}\n\n", speaker, msg.created_at));
        body.push_str(msg.content.trim());
        body.push_str("\n\n");
        if !msg.linked_task_ids.is_empty() {
            body.push_str(&format!(
                "- 关联任务 ID：{}\n\n",
                msg.linked_task_ids.join(", ")
            ));
        }
    }

    let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
    let topic = chat_topics::source(&conn, group_id, topic_id)?;
    let rel_path = workspace::create_document(root, "knowledge", &title, &doc_tags)?;
    let existing = workspace::read_document(root, &rel_path)?;
    let full_content = format!("{existing}{body}");
    workspace::save_document(root, &rel_path, &full_content)?;

    workspace::sync_specific_documents(&conn, root, std::slice::from_ref(&rel_path))?;
    if let Some(topic) = topic {
        conn.execute(
            "UPDATE documents SET project_id=?1 WHERE rel_path=?2",
            rusqlite::params![topic.project_id, rel_path],
        )
        .map_err(|e| e.to_string())?;
    }
    db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "知识库索引同步失败".to_string())
}

/// 将群聊记录（或指定的一组消息）一键整理并沉淀为知识库 Markdown 文档
#[tauri::command]
pub async fn save_chat_to_knowledge(
    app: AppHandle,
    state: State<'_, AppState>,
    group_id: String,
    topic_id: Option<String>,
    title: String,
    message_ids: Option<Vec<String>>,
    tags: Option<Vec<String>>,
) -> Result<Document, String> {
    let root = task_root(&state)?;
    let db_handle = state.db.clone();
    let root_for_task = root.clone();
    let doc = tauri::async_runtime::spawn_blocking(move || {
        save_chat_to_knowledge_inner(
            &db_handle,
            &root_for_task,
            &group_id,
            topic_id.as_deref(),
            &title,
            message_ids,
            tags,
        )
    })
    .await
    .map_err(|e| format!("沉淀知识库任务执行异常: {e}"))??;
    crate::advisor::spawn_background_embedding_sync(state.db.clone(), root);
    let _ = app.emit("documents-changed", json!({ "reason": "chat-saved" }));
    Ok(doc)
}

/// 将精彩对话结论一键追加到当前群默认工作目录的项目长期记忆卡（MEMORY.md）
#[tauri::command]
pub async fn save_chat_to_project_memory(
    state: State<'_, AppState>,
    group_id: String,
    entry: String,
    section: Option<String>,
) -> Result<String, String> {
    let trimmed = entry.trim().to_string();
    if trimmed.is_empty() {
        return Err("记忆内容不能为空".to_string());
    }
    let root = task_root(&state)?;
    let db_handle = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let work_dir = {
            let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
            if chat_topics::partitioned(&conn) {
                return Err("项目分区已启用，请将当前话题内容沉淀为项目文档".into());
            }
            let group = db::get_chat_group(&conn, &group_id)?
                .ok_or_else(|| format!("聊天群组不存在: {group_id}"))?;
            group
                .default_work_dir
                .filter(|d| !d.trim().is_empty())
                .ok_or_else(|| {
                    "请先在「群设置」中为当前群组绑定默认本地项目目录，再沉淀至项目记忆卡"
                        .to_string()
                })?
        };
        let path =
            crate::memory::append_project_memory(&root, &work_dir, &trimmed, section.as_deref())?;
        Ok(path.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| format!("写入项目记忆卡失败: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn save_chat_to_knowledge_finds_specific_messages_even_beyond_200() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = db::init(&root.join("chat_kb.db")).unwrap();
        let group = db::insert_chat_group(
            &conn,
            &ChatGroupInput {
                name: "财税咨询组".to_string(),
                description: Some("跨境电商税务合规".to_string()),
                default_work_dir: None,
                member_ids: Some(vec![]),
                pinned: Some(false),
                context_message_limit: Some(15),
            },
        )
        .unwrap();

        // 插入 210 条消息，验证按 message_ids 沉淀第 1 条历史消息不会被 200 条上限截断
        for i in 0..210 {
            let ts = format!("2026-12-08 10:{:02}:{:02}", i / 60, i % 60);
            db::insert_chat_message(
                &conn,
                &ChatMessage {
                    topic_id: None,
                    id: format!("msg-{i}"),
                    group_id: group.id.clone(),
                    sender_type: if i % 2 == 0 { "user" } else { "employee" }.to_string(),
                    sender_id: if i % 2 == 0 { "user" } else { "emp-1" }.to_string(),
                    content: format!("第 {i} 条财税对话内容"),
                    mentions: vec![],
                    reply_to_id: None,
                    linked_task_ids: vec![],
                    tool_calls_log: vec![],
                    attachments: vec![],
                    status: "done".to_string(),
                    created_at: ts.clone(),
                    updated_at: ts,
                },
            )
            .unwrap();
        }

        let db_handle = Arc::new(Mutex::new(conn));
        let doc = save_chat_to_knowledge_inner(
            &db_handle,
            root,
            &group.id,
            None,
            "历史财税问答沉淀",
            Some(vec!["msg-0".to_string(), "msg-1".to_string()]),
            Some(vec!["群聊沉淀".to_string(), "财税咨询组".to_string()]),
        )
        .expect("沉淀超过 200 条之前的历史消息应成功");

        assert_eq!(doc.title, "历史财税问答沉淀");
        let saved = workspace::read_document(root, &doc.rel_path).unwrap();
        assert!(saved.contains("第 0 条财税对话内容"));
        assert!(saved.contains("第 1 条财税对话内容"));
    }
}
