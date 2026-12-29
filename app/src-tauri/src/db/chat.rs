use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{now_string, Attachment};

pub const DEFAULT_CONTEXT_MESSAGE_LIMIT: i64 = 15;

/// 聊天群组实体
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGroup {
    pub id: String,
    pub name: String,
    pub description: String,
    pub default_work_dir: Option<String>,
    #[serde(default)]
    pub member_ids: Vec<String>,
    pub pinned: bool,
    /// 每次 @ 数字员工时自动携带的群聊历史消息条数（1–100，默认 15）
    #[serde(default = "default_context_limit")]
    pub context_message_limit: i64,
    pub created_at: String,
    pub updated_at: String,
}

fn default_context_limit() -> i64 {
    DEFAULT_CONTEXT_MESSAGE_LIMIT
}

/// 创建 / 更新聊天群组输入
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGroupInput {
    pub name: String,
    pub description: Option<String>,
    pub default_work_dir: Option<String>,
    pub member_ids: Option<Vec<String>>,
    pub pinned: Option<bool>,
    pub context_message_limit: Option<i64>,
}

/// 群聊消息中记录的工具调用 / 执行动作摘要
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatToolCallLog {
    pub tool: String,
    pub summary: String,
    pub status: String,
}

/// 群聊消息实体
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    #[serde(default)]
    pub topic_id: Option<String>,
    pub id: String,
    pub group_id: String,
    /// `user` / `employee` / `system`
    pub sender_type: String,
    /// 用户为 `"user"`，数字员工为 `employee.id`，系统为 `"system"`
    pub sender_id: String,
    pub content: String,
    /// 被 `@` 的数字员工 ID（按出现顺序去重）
    #[serde(default)]
    pub mentions: Vec<String>,
    pub reply_to_id: Option<String>,
    /// 本条消息创建或关联的 WorkSinan 任务 ID
    #[serde(default)]
    pub linked_task_ids: Vec<String>,
    #[serde(default)]
    pub tool_calls_log: Vec<ChatToolCallLog>,
    /// 消息附带的图片 / 文档附件
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// `done` / `streaming` / `running` / `failed` / `cancelled`
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

const GROUP_COLUMNS: &str = "id, name, COALESCE(description,''), default_work_dir, COALESCE(member_ids,'[]'), COALESCE(pinned,0), COALESCE(created_at,''), COALESCE(updated_at,''), COALESCE(context_message_limit,15)";
const MESSAGE_COLUMNS: &str = "id, group_id, COALESCE(sender_type,'user'), COALESCE(sender_id,'user'), COALESCE(content,''), COALESCE(mentions,'[]'), reply_to_id, COALESCE(linked_task_ids,'[]'), COALESCE(tool_calls_log,'[]'), COALESCE(status,'done'), COALESCE(created_at,''), COALESCE(updated_at,''), COALESCE(attachments,'[]'), topic_id";

const GROUP_NAME_MAX_LEN: usize = 60;

fn group_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatGroup> {
    let members_json: String = row.get(4)?;
    Ok(ChatGroup {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        default_work_dir: row.get(3)?,
        member_ids: serde_json::from_str(&members_json).unwrap_or_default(),
        pinned: row.get::<_, i64>(5)? != 0,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        context_message_limit: row.get::<_, i64>(8)?.clamp(1, 100),
    })
}

fn message_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatMessage> {
    let mentions_json: String = row.get(5)?;
    let linked_json: String = row.get(7)?;
    let tools_json: String = row.get(8)?;
    let attachments_json: String = row.get(12)?;
    Ok(ChatMessage {
        topic_id: row.get(13)?,
        id: row.get(0)?,
        group_id: row.get(1)?,
        sender_type: row.get(2)?,
        sender_id: row.get(3)?,
        content: row.get(4)?,
        mentions: serde_json::from_str(&mentions_json).unwrap_or_default(),
        reply_to_id: row.get(6)?,
        linked_task_ids: serde_json::from_str(&linked_json).unwrap_or_default(),
        tool_calls_log: serde_json::from_str(&tools_json).unwrap_or_default(),
        attachments: serde_json::from_str(&attachments_json).unwrap_or_default(),
        status: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

fn normalize_group_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("群组名称不能为空".to_string());
    }
    if trimmed.chars().count() > GROUP_NAME_MAX_LEN {
        return Err(format!("群组名称不能超过 {GROUP_NAME_MAX_LEN} 个字符"));
    }
    Ok(trimmed.to_string())
}

fn normalize_member_ids(raw: Option<Vec<String>>) -> Vec<String> {
    let mut out = Vec::new();
    for id in raw.unwrap_or_default() {
        let trimmed = id.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub fn list_chat_groups(conn: &Connection) -> Result<Vec<ChatGroup>, String> {
    let sql = format!(
        "SELECT {GROUP_COLUMNS} FROM chat_groups ORDER BY pinned DESC, updated_at DESC, created_at DESC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], group_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取聊天群组列表失败: {e}"))
}

pub fn get_chat_group(conn: &Connection, id: &str) -> Result<Option<ChatGroup>, String> {
    let sql = format!("SELECT {GROUP_COLUMNS} FROM chat_groups WHERE id = ?1");
    conn.query_row(&sql, params![id], group_from_row)
        .optional()
        .map_err(|e| format!("读取聊天群组失败: {e}"))
}

pub fn insert_chat_group(conn: &Connection, input: &ChatGroupInput) -> Result<ChatGroup, String> {
    let name = normalize_group_name(&input.name)?;
    let description = input
        .description
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_string();
    let default_work_dir = input
        .default_work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let member_ids = normalize_member_ids(input.member_ids.clone());
    let pinned = input.pinned.unwrap_or(false);
    let context_message_limit = input
        .context_message_limit
        .unwrap_or(DEFAULT_CONTEXT_MESSAGE_LIMIT)
        .clamp(1, 100);
    let now = now_string();
    let id = uuid::Uuid::new_v4().to_string();

    conn.execute(
        "INSERT INTO chat_groups (id, name, description, default_work_dir, member_ids, pinned, context_message_limit, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        params![
            id,
            name,
            description,
            default_work_dir,
            serde_json::to_string(&member_ids).unwrap_or_else(|_| "[]".to_string()),
            if pinned { 1 } else { 0 },
            context_message_limit,
            now,
        ],
    )
    .map_err(|e| format!("创建聊天群组失败: {e}"))?;

    Ok(ChatGroup {
        id,
        name,
        description,
        default_work_dir,
        member_ids,
        pinned,
        context_message_limit,
        created_at: now.clone(),
        updated_at: now,
    })
}

pub fn update_chat_group(
    conn: &Connection,
    id: &str,
    input: &ChatGroupInput,
) -> Result<ChatGroup, String> {
    let existing = get_chat_group(conn, id)?.ok_or_else(|| format!("聊天群组不存在: {id}"))?;
    let name = normalize_group_name(&input.name)?;
    let description = input
        .description
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_string();
    let default_work_dir = input
        .default_work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let member_ids = normalize_member_ids(input.member_ids.clone());
    let pinned = input.pinned.unwrap_or(existing.pinned);
    let context_message_limit = input
        .context_message_limit
        .unwrap_or(existing.context_message_limit)
        .clamp(1, 100);
    let now = now_string();

    conn.execute(
        "UPDATE chat_groups SET name=?1, description=?2, default_work_dir=?3, member_ids=?4, pinned=?5, context_message_limit=?6, updated_at=?7 WHERE id=?8",
        params![
            name,
            description,
            default_work_dir,
            serde_json::to_string(&member_ids).unwrap_or_else(|_| "[]".to_string()),
            if pinned { 1 } else { 0 },
            context_message_limit,
            now,
            id,
        ],
    )
    .map_err(|e| format!("更新聊天群组失败: {e}"))?;

    Ok(ChatGroup {
        id: existing.id,
        name,
        description,
        default_work_dir,
        member_ids,
        pinned,
        context_message_limit,
        created_at: existing.created_at,
        updated_at: now,
    })
}

pub fn delete_chat_group(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute_batch("BEGIN IMMEDIATE;")
        .map_err(|e| format!("开启事务失败: {e}"))?;
    let result = (|| -> Result<(), String> {
        let affected = conn
            .execute("DELETE FROM chat_groups WHERE id = ?1", params![id])
            .map_err(|e| format!("删除聊天群组失败: {e}"))?;
        if affected == 0 {
            return Err(format!("聊天群组不存在: {id}"));
        }
        conn.execute("DELETE FROM chat_messages WHERE group_id = ?1", params![id])
            .map_err(|e| format!("清理群聊消息失败: {e}"))?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT;")
                .map_err(|e| format!("提交事务失败: {e}"))?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
}

/// 首次启动且尚无群组时，自动创建一个默认「司南超级助手群」并拉入现有内置员工
pub fn seed_default_chat_group(conn: &Connection) -> Result<Option<ChatGroup>, String> {
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM chat_groups", [], |row| row.get(0))
        .map_err(|e| format!("统计聊天群组数量失败: {e}"))?;
    if count > 0 {
        return Ok(None);
    }
    let employees = super::list_employees(conn, true)?;
    let member_ids: Vec<String> = employees.into_iter().map(|e| e.id).collect();
    let group = insert_chat_group(
        conn,
        &ChatGroupInput {
            name: "司南超级助手群".to_string(),
            description: Some(
                "通过 @Jase、@晓诗、@资料官 协同完成开发建单、目录导入、代码审查与知识整理。"
                    .to_string(),
            ),
            default_work_dir: None,
            member_ids: Some(member_ids),
            pinned: Some(true),
            context_message_limit: Some(DEFAULT_CONTEXT_MESSAGE_LIMIT),
        },
    )?;
    Ok(Some(group))
}

// ------------------------------------------------------------------ 群聊消息

pub fn insert_chat_message(conn: &Connection, msg: &ChatMessage) -> Result<(), String> {
    super::chat_topics::check_message(conn, msg)?;
    conn.execute(
        "INSERT INTO chat_messages (
            id, group_id, sender_type, sender_id, content, mentions,
            reply_to_id, linked_task_ids, tool_calls_log, attachments, status, created_at, updated_at, topic_id
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            msg.id,
            msg.group_id,
            msg.sender_type,
            msg.sender_id,
            msg.content,
            serde_json::to_string(&msg.mentions).unwrap_or_else(|_| "[]".to_string()),
            msg.reply_to_id,
            serde_json::to_string(&msg.linked_task_ids).unwrap_or_else(|_| "[]".to_string()),
            serde_json::to_string(&msg.tool_calls_log).unwrap_or_else(|_| "[]".to_string()),
            serde_json::to_string(&msg.attachments).unwrap_or_else(|_| "[]".to_string()),
            msg.status,
            msg.created_at,
            msg.updated_at,
            msg.topic_id,
        ],
    )
    .map_err(|e| format!("保存群聊消息失败: {e}"))?;
    let _ = conn.execute(
        "UPDATE chat_groups SET updated_at = ?1 WHERE id = ?2",
        params![msg.updated_at, msg.group_id],
    );
    Ok(())
}

pub fn get_chat_message(conn: &Connection, id: &str) -> Result<Option<ChatMessage>, String> {
    let sql = format!("SELECT {MESSAGE_COLUMNS} FROM chat_messages WHERE id = ?1");
    conn.query_row(&sql, params![id], message_from_row)
        .optional()
        .map_err(|e| format!("读取群聊消息失败: {e}"))
}

pub fn update_chat_message(
    conn: &Connection,
    id: &str,
    content: &str,
    status: &str,
    linked_task_ids: &[String],
    tool_calls_log: &[ChatToolCallLog],
) -> Result<Option<ChatMessage>, String> {
    let now = now_string();
    conn.execute(
        "UPDATE chat_messages SET content=?1, status=?2, linked_task_ids=?3, tool_calls_log=?4, updated_at=?5 WHERE id=?6",
        params![
            content,
            status,
            serde_json::to_string(linked_task_ids).unwrap_or_else(|_| "[]".to_string()),
            serde_json::to_string(tool_calls_log).unwrap_or_else(|_| "[]".to_string()),
            now,
            id,
        ],
    )
    .map_err(|e| format!("更新群聊消息失败: {e}"))?;
    get_chat_message(conn, id)
}

/// 仅更新一条群聊消息的正文与 @ 提及（用于用户重新编辑已发送的指令，保留附件与关联信息）
pub fn update_chat_message_content(
    conn: &Connection,
    id: &str,
    content: &str,
    mentions: &[String],
) -> Result<Option<ChatMessage>, String> {
    let now = now_string();
    conn.execute(
        "UPDATE chat_messages SET content=?1, mentions=?2, updated_at=?3 WHERE id=?4",
        params![
            content,
            serde_json::to_string(mentions).unwrap_or_else(|_| "[]".to_string()),
            now,
            id,
        ],
    )
    .map_err(|e| format!("更新群聊消息正文失败: {e}"))?;
    get_chat_message(conn, id)
}

/// 删除一条群聊消息及其直接回复（`reply_to_id` 指向它的员工/系统消息），
/// 返回实际删除的消息 ID，便于前端逐条移除并刷新列表。
pub fn delete_chat_message_thread(
    conn: &Connection,
    group_id: &str,
    message_id: &str,
) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id FROM chat_messages
             WHERE group_id = ?1 AND (id = ?2 OR reply_to_id = ?2)",
        )
        .map_err(|e| format!("查询待删除群聊消息失败: {e}"))?;
    let ids: Vec<String> = stmt
        .query_map(params![group_id, message_id], |row| row.get::<_, String>(0))
        .map_err(|e| format!("读取待删除群聊消息失败: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析待删除群聊消息失败: {e}"))?;
    drop(stmt);
    conn.execute(
        "DELETE FROM chat_messages WHERE group_id = ?1 AND (id = ?2 OR reply_to_id = ?2)",
        params![group_id, message_id],
    )
    .map_err(|e| format!("删除群聊消息失败: {e}"))?;
    Ok(ids)
}

/// 返回某条用户指令下仍在执行中的员工回复 ID（用于删除 / 编辑前主动中止）
pub fn list_running_replies(conn: &Connection, message_id: &str) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id FROM chat_messages
             WHERE reply_to_id = ?1 AND status IN ('running','streaming')",
        )
        .map_err(|e| format!("查询执行中回复失败: {e}"))?;
    let ids: Vec<String> = stmt
        .query_map(params![message_id], |row| row.get::<_, String>(0))
        .map_err(|e| format!("读取执行中回复失败: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析执行中回复失败: {e}"))?;
    Ok(ids)
}

/// 返回某条群聊回复消息派发、且当前仍处于 `running` 状态的后台任务 ID（用于群聊中止时联动中止子任务）
pub fn list_running_tasks_for_chat_message(
    conn: &Connection,
    message_id: &str,
) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id FROM tasks
             WHERE source_message_id = ?1 AND status = 'running'",
        )
        .map_err(|e| format!("查询群聊关联运行中任务失败: {e}"))?;
    let ids: Vec<String> = stmt
        .query_map(params![message_id], |row| row.get::<_, String>(0))
        .map_err(|e| format!("读取群聊关联运行中任务失败: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析群聊关联运行中任务失败: {e}"))?;
    Ok(ids)
}

/// 返回指定群组内全部仍处于 `running` / `streaming` 状态的回复 ID（用于清空群聊 / 删除群组前联动中止）
pub fn list_running_replies_in_group(
    conn: &Connection,
    group_id: &str,
) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id FROM chat_messages
             WHERE group_id = ?1 AND status IN ('running','streaming')",
        )
        .map_err(|e| format!("查询群组执行中回复失败: {e}"))?;
    let ids: Vec<String> = stmt
        .query_map(params![group_id], |row| row.get::<_, String>(0))
        .map_err(|e| format!("读取群组执行中回复失败: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析群组执行中回复失败: {e}"))?;
    Ok(ids)
}

/// 返回指定群组内带附件的消息 ID（用于清空群聊 / 删除群组时清理磁盘附件目录）
pub fn list_group_attachment_message_ids(
    conn: &Connection,
    group_id: &str,
) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id FROM chat_messages
             WHERE group_id = ?1 AND attachments IS NOT NULL AND attachments != '' AND attachments != '[]'",
        )
        .map_err(|e| format!("查询群组附件消息失败: {e}"))?;
    let ids: Vec<String> = stmt
        .query_map(params![group_id], |row| row.get::<_, String>(0))
        .map_err(|e| format!("读取群组附件消息失败: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析群组附件消息失败: {e}"))?;
    Ok(ids)
}

/// 删除某条用户指令下的全部直接回复（保留用户消息本身），返回删除的回复 ID。
pub fn delete_chat_replies(
    conn: &Connection,
    group_id: &str,
    message_id: &str,
) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id FROM chat_messages
             WHERE group_id = ?1 AND reply_to_id = ?2",
        )
        .map_err(|e| format!("查询待删除回复失败: {e}"))?;
    let ids: Vec<String> = stmt
        .query_map(params![group_id, message_id], |row| row.get::<_, String>(0))
        .map_err(|e| format!("读取待删除回复失败: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析待删除回复失败: {e}"))?;
    drop(stmt);
    conn.execute(
        "DELETE FROM chat_messages WHERE group_id = ?1 AND reply_to_id = ?2",
        params![group_id, message_id],
    )
    .map_err(|e| format!("删除群聊回复失败: {e}"))?;
    Ok(ids)
}

/// 按时间正序返回群聊最近的 `limit` 条消息
pub fn list_chat_messages(
    conn: &Connection,
    group_id: &str,
    limit: i64,
) -> Result<Vec<ChatMessage>, String> {
    list_topic_messages(conn, group_id, None, limit)
}

pub fn list_topic_messages(
    conn: &Connection,
    group_id: &str,
    topic_id: Option<&str>,
    limit: i64,
) -> Result<Vec<ChatMessage>, String> {
    let limit = limit.clamp(1, 500);
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM (
            SELECT *, rowid AS _rid
            FROM chat_messages
            WHERE group_id = ?1 AND topic_id IS ?3
            ORDER BY created_at DESC, rowid DESC
            LIMIT ?2
        ) ORDER BY created_at ASC, _rid ASC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![group_id, limit, topic_id], message_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取群聊消息列表失败: {e}"))
}

pub fn clear_chat_messages(conn: &Connection, group_id: &str) -> Result<i64, String> {
    let count = conn
        .execute(
            "DELETE FROM chat_messages WHERE group_id = ?1",
            params![group_id],
        )
        .map_err(|e| format!("清空群聊消息失败: {e}"))?;
    Ok(count as i64)
}

/// 应用异常退出后重启时，把遗留的 running/streaming 群聊消息复位为 failed
pub fn reset_interrupted_chat_messages(conn: &Connection) -> Result<usize, String> {
    let now = now_string();
    conn.execute(
        "UPDATE chat_messages
         SET status = 'failed',
             content = CASE
                 WHEN TRIM(COALESCE(content, '')) = '' THEN '应用上次异常退出，本次回复已中断。'
                 ELSE content || char(10) || char(10) || '> （应用上次异常退出，本次回复已中断）'
             END,
             updated_at = ?1
         WHERE status IN ('running', 'streaming')",
        params![now],
    )
    .map_err(|e| format!("复位中断的群聊消息失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn test_conn() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("chat.db")).unwrap();
        (dir, conn)
    }

    #[test]
    fn group_and_message_crud_and_cascade_delete() {
        let (_dir, conn) = test_conn();
        let seeded = db::seed_default_employees(&conn, true).unwrap();
        let member_ids: Vec<String> = seeded.iter().map(|e| e.id.clone()).collect();

        let group = insert_chat_group(
            &conn,
            &ChatGroupInput {
                name: "WorkSinan 研发组".to_string(),
                description: Some("开发与审查协作".to_string()),
                default_work_dir: Some("/tmp/proj".to_string()),
                member_ids: Some(member_ids.clone()),
                pinned: Some(true),
                context_message_limit: Some(30),
            },
        )
        .expect("创建群组应成功");
        assert_eq!(group.member_ids.len(), 3);
        assert!(group.pinned);

        let now = now_string();
        let msg = ChatMessage {
            topic_id: None,
            id: "msg-1".to_string(),
            group_id: group.id.clone(),
            sender_type: "user".to_string(),
            sender_id: "user".to_string(),
            content: "@Jase 帮我新建待办".to_string(),
            mentions: vec![member_ids[0].clone()],
            reply_to_id: None,
            linked_task_ids: vec![],
            tool_calls_log: vec![],
            attachments: vec![],
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        insert_chat_message(&conn, &msg).expect("插入消息应成功");

        let list = list_chat_messages(&conn, &group.id, 50).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].content, "@Jase 帮我新建待办");

        let updated = update_chat_message(
            &conn,
            "msg-1",
            "@Jase 帮我新建待办（已更新）",
            "done",
            &["task-123".to_string()],
            &[ChatToolCallLog {
                tool: "create_subtask".to_string(),
                summary: "新建任务".to_string(),
                status: "ok".to_string(),
            }],
        )
        .unwrap()
        .unwrap();
        assert_eq!(updated.linked_task_ids, vec!["task-123".to_string()]);
        assert_eq!(updated.tool_calls_log.len(), 1);

        delete_chat_group(&conn, &group.id).expect("删除群组应成功");
        assert!(get_chat_group(&conn, &group.id).unwrap().is_none());
        assert!(list_chat_messages(&conn, &group.id, 50).unwrap().is_empty());
    }

    #[test]
    fn seed_default_chat_group_creates_once() {
        let (_dir, conn) = test_conn();
        db::seed_default_employees(&conn, true).unwrap();
        let created = seed_default_chat_group(&conn)
            .unwrap()
            .expect("首次应创建默认群组");
        assert_eq!(created.member_ids.len(), 3);
        assert!(seed_default_chat_group(&conn).unwrap().is_none());
    }

    #[test]
    fn edit_content_and_delete_message_thread() {
        let (_dir, conn) = test_conn();
        let seeded = db::seed_default_employees(&conn, true).unwrap();
        let member_ids: Vec<String> = seeded.iter().map(|e| e.id.clone()).collect();
        let group = insert_chat_group(
            &conn,
            &ChatGroupInput {
                name: "编辑与删除测试".to_string(),
                description: None,
                default_work_dir: None,
                member_ids: Some(member_ids.clone()),
                pinned: None,
                context_message_limit: None,
            },
        )
        .unwrap();
        let now = now_string();
        let user_msg = ChatMessage {
            topic_id: None,
            id: "user-msg".to_string(),
            group_id: group.id.clone(),
            sender_type: "user".to_string(),
            sender_id: "user".to_string(),
            content: "@Jase 旧内容".to_string(),
            mentions: vec![member_ids[0].clone()],
            reply_to_id: None,
            linked_task_ids: vec![],
            tool_calls_log: vec![],
            attachments: vec![],
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        insert_chat_message(&conn, &user_msg).unwrap();
        let reply = ChatMessage {
            topic_id: None,
            id: "reply-msg".to_string(),
            group_id: group.id.clone(),
            sender_type: "employee".to_string(),
            sender_id: member_ids[0].clone(),
            content: "旧回复".to_string(),
            mentions: vec![],
            reply_to_id: Some(user_msg.id.clone()),
            linked_task_ids: vec![],
            tool_calls_log: vec![],
            attachments: vec![],
            status: "running".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        insert_chat_message(&conn, &reply).unwrap();

        // 编辑后正文与 @ 提及同步更新，附件等字段保持
        let edited = update_chat_message_content(
            &conn,
            &user_msg.id,
            "@晓诗 新内容",
            &[member_ids[1].clone()],
        )
        .unwrap()
        .unwrap();
        assert_eq!(edited.content, "@晓诗 新内容");
        assert_eq!(edited.mentions, vec![member_ids[1].clone()]);

        // 运行中的回复可被识别，随后随消息线程一并删除
        assert_eq!(
            list_running_replies(&conn, &user_msg.id).unwrap(),
            vec!["reply-msg".to_string()]
        );
        let deleted = delete_chat_message_thread(&conn, &group.id, &user_msg.id).unwrap();
        assert_eq!(deleted.len(), 2);
        assert!(list_chat_messages(&conn, &group.id, 50).unwrap().is_empty());
    }
}
