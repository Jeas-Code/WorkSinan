use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::{now_string, ChatToolCallLog};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickChatAttachmentMeta {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickChatSession {
    pub id: String,
    pub title: String,
    /// `"tool"` 或 `"employee"`
    pub target_type: String,
    pub tool_key: Option<String>,
    pub employee_id: Option<String>,
    pub engine_label: String,
    pub work_dir: Option<String>,
    pub enable_workspace_mcp: bool,
    pub message_count: i64,
    pub last_preview: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickChatMessage {
    pub id: String,
    pub session_id: String,
    /// `"user"` 或 `"assistant"`
    pub role: String,
    pub content: String,
    pub engine_label: Option<String>,
    /// `"streaming"` | `"done"` | `"error"` | `"aborted"`
    pub status: String,
    #[serde(default)]
    pub attachments: Vec<QuickChatAttachmentMeta>,
    #[serde(default)]
    pub tool_calls_log: Vec<ChatToolCallLog>,
    #[serde(default)]
    pub linked_task_ids: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickChatSessionFilter {
    pub keyword: Option<String>,
    pub tool_key: Option<String>,
    pub employee_id: Option<String>,
    /// 按创建日期前缀过滤，例如 `"2026-12-13"`
    pub date_prefix: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickChatSessionPatch {
    pub title: Option<String>,
    pub target_type: Option<String>,
    pub tool_key: Option<String>,
    pub employee_id: Option<String>,
    pub engine_label: Option<String>,
    pub work_dir: Option<String>,
    pub clear_work_dir: Option<bool>,
    pub enable_workspace_mcp: Option<bool>,
}

fn map_session(row: &Row<'_>) -> rusqlite::Result<QuickChatSession> {
    Ok(QuickChatSession {
        id: row.get(0)?,
        title: row.get(1)?,
        target_type: row.get(2)?,
        tool_key: row.get(3)?,
        employee_id: row.get(4)?,
        engine_label: row.get(5)?,
        work_dir: row.get(6)?,
        enable_workspace_mcp: row.get::<_, i64>(7)? != 0,
        message_count: row.get(8)?,
        last_preview: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

fn map_message(row: &Row<'_>) -> rusqlite::Result<QuickChatMessage> {
    let attachments_raw: String = row.get(6)?;
    let tool_logs_raw: String = row.get(7)?;
    let linked_raw: String = row.get(8)?;
    Ok(QuickChatMessage {
        id: row.get(0)?,
        session_id: row.get(1)?,
        role: row.get(2)?,
        content: row.get(3)?,
        engine_label: row.get(4)?,
        status: row.get(5)?,
        attachments: serde_json::from_str(&attachments_raw).unwrap_or_default(),
        tool_calls_log: serde_json::from_str(&tool_logs_raw).unwrap_or_default(),
        linked_task_ids: serde_json::from_str(&linked_raw).unwrap_or_default(),
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

pub fn make_session_title(prompt: &str, fallback_label: &str) -> String {
    let first_line = prompt
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let cleaned = first_line
        .trim_start_matches(['#', '-', '*', '>', ' '])
        .trim();
    if cleaned.is_empty() {
        return format!("与 {fallback_label} 的对话");
    }
    let count = cleaned.chars().count();
    if count <= 32 {
        cleaned.to_string()
    } else {
        let head: String = cleaned.chars().take(32).collect();
        format!("{head}…")
    }
}

fn make_preview(text: &str) -> String {
    let single = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let count = single.chars().count();
    if count <= 90 {
        single
    } else {
        let head: String = single.chars().take(90).collect();
        format!("{head}…")
    }
}

pub fn insert_quick_chat_session(
    conn: &Connection,
    session: &QuickChatSession,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO quick_chat_sessions
            (id, title, target_type, tool_key, employee_id, engine_label, work_dir,
             enable_workspace_mcp, message_count, last_preview, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            session.id,
            session.title,
            session.target_type,
            session.tool_key,
            session.employee_id,
            session.engine_label,
            session.work_dir,
            if session.enable_workspace_mcp { 1 } else { 0 },
            session.message_count,
            session.last_preview,
            session.created_at,
            session.updated_at,
        ],
    )
    .map_err(|e| format!("创建快捷对话会话失败: {e}"))?;
    Ok(())
}

pub fn get_quick_chat_session(
    conn: &Connection,
    id: &str,
) -> Result<Option<QuickChatSession>, String> {
    conn.query_row(
        "SELECT id, title, target_type, tool_key, employee_id, engine_label, work_dir,
                enable_workspace_mcp, message_count, last_preview, created_at, updated_at
         FROM quick_chat_sessions WHERE id = ?1",
        [id],
        map_session,
    )
    .optional()
    .map_err(|e| format!("查询快捷对话会话失败: {e}"))
}

pub fn list_quick_chat_sessions(
    conn: &Connection,
    filter: &QuickChatSessionFilter,
) -> Result<Vec<QuickChatSession>, String> {
    let mut sql = String::from(
        "SELECT s.id, s.title, s.target_type, s.tool_key, s.employee_id, s.engine_label,
                s.work_dir, s.enable_workspace_mcp, s.message_count, s.last_preview,
                s.created_at, s.updated_at
         FROM quick_chat_sessions s
         WHERE 1 = 1",
    );
    let mut values: Vec<rusqlite::types::Value> = Vec::new();

    if let Some(tool_key) = filter
        .tool_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sql.push_str(" AND s.target_type = 'tool' AND s.tool_key = ?");
        values.push(rusqlite::types::Value::Text(tool_key.to_string()));
    }
    if let Some(emp_id) = filter
        .employee_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sql.push_str(" AND s.target_type = 'employee' AND s.employee_id = ?");
        values.push(rusqlite::types::Value::Text(emp_id.to_string()));
    }
    if let Some(date_prefix) = filter
        .date_prefix
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sql.push_str(" AND s.created_at LIKE ?");
        values.push(rusqlite::types::Value::Text(format!("{date_prefix}%")));
    }
    if let Some(kw) = filter
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let pat = format!("%{kw}%");
        sql.push_str(
            " AND (s.title LIKE ? OR s.last_preview LIKE ? OR s.engine_label LIKE ?
                   OR EXISTS (SELECT 1 FROM quick_chat_messages m
                              WHERE m.session_id = s.id AND m.content LIKE ?))",
        );
        values.push(rusqlite::types::Value::Text(pat.clone()));
        values.push(rusqlite::types::Value::Text(pat.clone()));
        values.push(rusqlite::types::Value::Text(pat.clone()));
        values.push(rusqlite::types::Value::Text(pat));
    }

    let limit = filter.limit.unwrap_or(200).clamp(1, 500);
    sql.push_str(" ORDER BY s.updated_at DESC, s.created_at DESC LIMIT ?");
    values.push(rusqlite::types::Value::Integer(limit));

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("查询快捷对话列表失败: {e}"))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values.iter()), map_session)
        .map_err(|e| format!("读取快捷对话列表失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析快捷对话列表失败: {e}"))
}

pub fn update_quick_chat_session(
    conn: &Connection,
    id: &str,
    patch: &QuickChatSessionPatch,
) -> Result<Option<QuickChatSession>, String> {
    let Some(mut current) = get_quick_chat_session(conn, id)? else {
        return Ok(None);
    };
    if let Some(ref title) = patch.title {
        let trimmed = title.trim();
        if !trimmed.is_empty() {
            current.title = trimmed.to_string();
        }
    }
    if let Some(ref target_type) = patch.target_type {
        if matches!(target_type.as_str(), "tool" | "employee") {
            current.target_type = target_type.clone();
            if target_type == "tool" {
                current.employee_id = None;
            } else {
                current.tool_key = None;
            }
        }
    }
    if let Some(ref tool_key) = patch.tool_key {
        let trimmed = tool_key.trim();
        current.tool_key = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Some(ref emp_id) = patch.employee_id {
        let trimmed = emp_id.trim();
        current.employee_id = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Some(ref label) = patch.engine_label {
        let trimmed = label.trim();
        if !trimmed.is_empty() {
            current.engine_label = trimmed.to_string();
        }
    }
    if patch.clear_work_dir.unwrap_or(false) {
        current.work_dir = None;
    } else if let Some(ref wd) = patch.work_dir {
        let trimmed = wd.trim();
        current.work_dir = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Some(flag) = patch.enable_workspace_mcp {
        current.enable_workspace_mcp = flag;
    }
    current.updated_at = now_string();

    conn.execute(
        "UPDATE quick_chat_sessions
         SET title = ?1, target_type = ?2, tool_key = ?3, employee_id = ?4,
             engine_label = ?5, work_dir = ?6, enable_workspace_mcp = ?7, updated_at = ?8
         WHERE id = ?9",
        params![
            current.title,
            current.target_type,
            current.tool_key,
            current.employee_id,
            current.engine_label,
            current.work_dir,
            if current.enable_workspace_mcp { 1 } else { 0 },
            current.updated_at,
            current.id,
        ],
    )
    .map_err(|e| format!("更新快捷对话会话失败: {e}"))?;
    Ok(Some(current))
}

pub fn delete_quick_chat_session(conn: &Connection, id: &str) -> Result<bool, String> {
    conn.execute(
        "DELETE FROM quick_chat_messages WHERE session_id = ?1",
        [id],
    )
    .map_err(|e| format!("删除会话消息失败: {e}"))?;
    let affected = conn
        .execute("DELETE FROM quick_chat_sessions WHERE id = ?1", [id])
        .map_err(|e| format!("删除快捷对话会话失败: {e}"))?;
    Ok(affected > 0)
}

pub fn insert_quick_chat_message(conn: &Connection, msg: &QuickChatMessage) -> Result<(), String> {
    let att_json = serde_json::to_string(&msg.attachments).unwrap_or_else(|_| "[]".to_string());
    let logs_json = serde_json::to_string(&msg.tool_calls_log).unwrap_or_else(|_| "[]".to_string());
    let tasks_json =
        serde_json::to_string(&msg.linked_task_ids).unwrap_or_else(|_| "[]".to_string());

    conn.execute(
        "INSERT INTO quick_chat_messages
            (id, session_id, role, content, engine_label, status,
             attachments, tool_calls_log, linked_task_ids, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            msg.id,
            msg.session_id,
            msg.role,
            msg.content,
            msg.engine_label,
            msg.status,
            att_json,
            logs_json,
            tasks_json,
            msg.created_at,
            msg.updated_at,
        ],
    )
    .map_err(|e| format!("写入快捷对话消息失败: {e}"))?;

    let preview = if !msg.content.trim().is_empty() {
        Some(make_preview(&msg.content))
    } else if !msg.attachments.is_empty() {
        Some(format!("[附件 {} 个]", msg.attachments.len()))
    } else {
        None
    };

    if let Some(pv) = preview {
        let _ = conn.execute(
            "UPDATE quick_chat_sessions
             SET message_count = (SELECT COUNT(*) FROM quick_chat_messages WHERE session_id = ?1),
                 last_preview = ?2,
                 updated_at = ?3
             WHERE id = ?1",
            params![msg.session_id, pv, msg.updated_at],
        );
    } else {
        let _ = conn.execute(
            "UPDATE quick_chat_sessions
             SET message_count = (SELECT COUNT(*) FROM quick_chat_messages WHERE session_id = ?1),
                 updated_at = ?2
             WHERE id = ?1",
            params![msg.session_id, msg.updated_at],
        );
    }
    Ok(())
}

pub fn update_quick_chat_message(
    conn: &Connection,
    id: &str,
    content: &str,
    status: &str,
    engine_label: Option<&str>,
    tool_calls_log: &[ChatToolCallLog],
    linked_task_ids: &[String],
) -> Result<Option<QuickChatMessage>, String> {
    let now = now_string();
    let logs_json = serde_json::to_string(tool_calls_log).unwrap_or_else(|_| "[]".to_string());
    let tasks_json = serde_json::to_string(linked_task_ids).unwrap_or_else(|_| "[]".to_string());

    let affected = conn
        .execute(
            "UPDATE quick_chat_messages
             SET content = ?1,
                 status = ?2,
                 engine_label = COALESCE(?3, engine_label),
                 tool_calls_log = ?4,
                 linked_task_ids = ?5,
                 updated_at = ?6
             WHERE id = ?7",
            params![
                content,
                status,
                engine_label,
                logs_json,
                tasks_json,
                now,
                id
            ],
        )
        .map_err(|e| format!("更新快捷对话消息失败: {e}"))?;
    if affected == 0 {
        return Ok(None);
    }

    let updated = conn
        .query_row(
            "SELECT id, session_id, role, content, engine_label, status,
                    attachments, tool_calls_log, linked_task_ids, created_at, updated_at
             FROM quick_chat_messages WHERE id = ?1",
            [id],
            map_message,
        )
        .optional()
        .map_err(|e| format!("读取更新后的快捷对话消息失败: {e}"))?;

    if let Some(ref msg) = updated {
        if !msg.content.trim().is_empty() {
            let pv = make_preview(&msg.content);
            let _ = conn.execute(
                "UPDATE quick_chat_sessions SET last_preview = ?1, updated_at = ?2 WHERE id = ?3",
                params![pv, now, msg.session_id],
            );
        } else {
            let _ = conn.execute(
                "UPDATE quick_chat_sessions SET updated_at = ?1 WHERE id = ?2",
                params![now, msg.session_id],
            );
        }
    }
    Ok(updated)
}

pub fn list_quick_chat_messages(
    conn: &Connection,
    session_id: &str,
    limit: i64,
) -> Result<Vec<QuickChatMessage>, String> {
    let capped = limit.clamp(1, 500);
    let mut stmt = conn
        .prepare(
            "SELECT id, session_id, role, content, engine_label, status,
                    attachments, tool_calls_log, linked_task_ids, created_at, updated_at
             FROM (
                SELECT id, session_id, role, content, engine_label, status,
                       attachments, tool_calls_log, linked_task_ids, created_at, updated_at, rowid
                FROM quick_chat_messages
                WHERE session_id = ?1
                ORDER BY created_at DESC, rowid DESC
                LIMIT ?2
             ) sub
             ORDER BY created_at ASC, rowid ASC",
        )
        .map_err(|e| format!("查询快捷对话消息失败: {e}"))?;
    let rows = stmt
        .query_map(params![session_id, capped], map_message)
        .map_err(|e| format!("读取快捷对话消息失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析快捷对话消息失败: {e}"))
}

pub fn reset_interrupted_quick_chat_messages(conn: &Connection) -> Result<usize, String> {
    let now = now_string();
    conn.execute(
        "UPDATE quick_chat_messages
         SET status = 'aborted',
             content = CASE WHEN TRIM(content) = '' THEN '上次对话因应用重启中断' ELSE content END,
             updated_at = ?1
         WHERE status = 'streaming'",
        [now],
    )
    .map_err(|e| format!("复位中断的快捷对话消息失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn quick_chat_session_crud_and_filtering_work() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("qc.db")).unwrap();

        let s1 = QuickChatSession {
            id: "sess-claude".to_string(),
            title: make_session_title("帮我查下最近的会议纪要", "Claude Code"),
            target_type: "tool".to_string(),
            tool_key: Some("claude_cli".to_string()),
            employee_id: None,
            engine_label: "Claude Code".to_string(),
            work_dir: Some("/tmp/proj".to_string()),
            enable_workspace_mcp: true,
            message_count: 0,
            last_preview: String::new(),
            created_at: "2026-12-13 10:00:00".to_string(),
            updated_at: "2026-12-13 10:00:00".to_string(),
        };
        let s2 = QuickChatSession {
            id: "sess-emp".to_string(),
            title: "与 @Jase 讨论重构".to_string(),
            target_type: "employee".to_string(),
            tool_key: None,
            employee_id: Some("emp-jase".to_string()),
            engine_label: "@Jase".to_string(),
            work_dir: None,
            enable_workspace_mcp: true,
            message_count: 0,
            last_preview: String::new(),
            created_at: "2026-12-12 09:00:00".to_string(),
            updated_at: "2026-12-12 09:00:00".to_string(),
        };
        insert_quick_chat_session(&conn, &s1).unwrap();
        insert_quick_chat_session(&conn, &s2).unwrap();

        let m1 = QuickChatMessage {
            id: "m1".to_string(),
            session_id: "sess-claude".to_string(),
            role: "user".to_string(),
            content: "帮我查下最近的会议纪要，包含越南提效工具".to_string(),
            engine_label: None,
            status: "done".to_string(),
            attachments: vec![],
            tool_calls_log: vec![],
            linked_task_ids: vec![],
            created_at: "2026-12-13 10:00:01".to_string(),
            updated_at: "2026-12-13 10:00:01".to_string(),
        };
        let m2 = QuickChatMessage {
            id: "m2".to_string(),
            session_id: "sess-claude".to_string(),
            role: "assistant".to_string(),
            content: String::new(),
            engine_label: Some("Claude Code".to_string()),
            status: "streaming".to_string(),
            attachments: vec![],
            tool_calls_log: vec![],
            linked_task_ids: vec![],
            created_at: "2026-12-13 10:00:02".to_string(),
            updated_at: "2026-12-13 10:00:02".to_string(),
        };
        insert_quick_chat_message(&conn, &m1).unwrap();
        insert_quick_chat_message(&conn, &m2).unwrap();

        let updated_m2 = update_quick_chat_message(
            &conn,
            "m2",
            "最近一次会议纪要是 2026-12-11 的越南提效工具使用说明。",
            "done",
            Some("Claude Code"),
            &[ChatToolCallLog {
                tool: "list_workspace_docs".to_string(),
                summary: "共列出 26 篇文档".to_string(),
                status: "ok".to_string(),
            }],
            &[],
        )
        .unwrap()
        .unwrap();
        assert_eq!(updated_m2.status, "done");
        assert_eq!(updated_m2.tool_calls_log.len(), 1);

        // 按工具筛选
        let by_tool = list_quick_chat_sessions(
            &conn,
            &QuickChatSessionFilter {
                tool_key: Some("claude_cli".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(by_tool.len(), 1);
        assert_eq!(by_tool[0].id, "sess-claude");
        assert_eq!(by_tool[0].message_count, 2);

        // 按数字员工筛选
        let by_emp = list_quick_chat_sessions(
            &conn,
            &QuickChatSessionFilter {
                employee_id: Some("emp-jase".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(by_emp.len(), 1);
        assert_eq!(by_emp[0].id, "sess-emp");

        // 按创建日期筛选
        let by_date = list_quick_chat_sessions(
            &conn,
            &QuickChatSessionFilter {
                date_prefix: Some("2026-12-12".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(by_date.len(), 1);
        assert_eq!(by_date[0].id, "sess-emp");

        // 按消息正文关键词筛选
        let by_kw = list_quick_chat_sessions(
            &conn,
            &QuickChatSessionFilter {
                keyword: Some("越南提效工具".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(by_kw.len(), 1);
        assert_eq!(by_kw[0].id, "sess-claude");

        // 重命名并删除
        let renamed = update_quick_chat_session(
            &conn,
            "sess-claude",
            &QuickChatSessionPatch {
                title: Some("越南会议纪要查询".to_string()),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(renamed.title, "越南会议纪要查询");

        let msgs = list_quick_chat_messages(&conn, "sess-claude", 50).unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].id, "m1");
        assert_eq!(msgs[1].id, "m2");

        assert!(delete_quick_chat_session(&conn, "sess-claude").unwrap());
        assert!(get_quick_chat_session(&conn, "sess-claude")
            .unwrap()
            .is_none());
        assert!(list_quick_chat_messages(&conn, "sess-claude", 50)
            .unwrap()
            .is_empty());
    }
}
