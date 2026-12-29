use super::{ChatMessage, Task};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

#[path = "chat_forward.rs"]
pub mod forward;

#[cfg(test)]
#[path = "chat_topics_test.rs"]
mod tests;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTopic {
    pub id: String,
    pub group_id: String,
    pub project_id: String,
    pub project_name: String,
    pub name: String,
    pub archived: bool,
    pub work_dir: Option<String>,
    pub goal_id: Option<String>,
}

const SELECT: &str = "SELECT t.id,t.group_id,t.project_id,p.name,t.name,
    (t.archived OR p.archived),p.work_dir,t.goal_id FROM chat_topics t JOIN projects p ON p.id=t.project_id";

fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatTopic> {
    Ok(ChatTopic {
        id: row.get(0)?,
        group_id: row.get(1)?,
        project_id: row.get(2)?,
        project_name: row.get(3)?,
        name: row.get(4)?,
        archived: row.get(5)?,
        work_dir: row.get(6)?,
        goal_id: row.get(7)?,
    })
}

fn sql(err: rusqlite::Error) -> String {
    err.to_string()
}

pub fn partitioned(c: &Connection) -> bool {
    c.query_row("SELECT EXISTS(SELECT 1 FROM projects)", [], |r| r.get(0))
        .unwrap_or(true)
}

pub fn list(c: &Connection, group: &str) -> Result<Vec<ChatTopic>, String> {
    let mut q = c
        .prepare(&format!(
            "{SELECT} WHERE t.group_id=?1 ORDER BY t.archived,p.name,t.name,t.id"
        ))
        .map_err(sql)?;
    let rows = q.query_map([group], from_row).map_err(sql)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(sql)
}

pub fn source(
    c: &Connection,
    group: &str,
    topic: Option<&str>,
) -> Result<Option<ChatTopic>, String> {
    let Some(id) = topic else { return Ok(None) };
    let t = c
        .query_row(
            &format!("{SELECT} WHERE t.group_id=?1 AND t.id=?2"),
            params![group, id],
            from_row,
        )
        .optional()
        .map_err(sql)?
        .ok_or("话题不存在或不属于当前群")?;
    if t.archived {
        return Err("话题或所属项目已归档，当前仅可查看".into());
    }
    Ok(Some(t))
}

pub fn create(
    c: &Connection,
    group: &str,
    project: &str,
    name: &str,
    goal: Option<&str>,
) -> Result<ChatTopic, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err("话题名称须为 1–100 个字符".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let added = c
        .execute(
            "INSERT OR IGNORE INTO chat_topics(id,group_id,project_id,name,goal_id,created_at)
        SELECT ?1,?2,id,?4,?5,?6 FROM projects WHERE id=?3 AND archived=0",
            params![id, group, project, name, goal, super::now_string()],
        )
        .map_err(sql)?;
    if added != 1 {
        return Err("话题已存在，或所属项目已归档".into());
    }
    source(c, group, Some(&id))?.ok_or_else(|| "无法读取话题".into())
}

pub fn for_goal(c: &Connection, goal: &super::Goal) -> Result<Option<String>, String> {
    let project: Option<String> = c
        .query_row(
            "SELECT project_id FROM goals WHERE id=?1",
            [&goal.id],
            |r| r.get(0),
        )
        .map_err(sql)?;
    let Some(project) = project else {
        return Ok(None);
    };
    let existing: Option<String> = c
        .query_row(
            "SELECT id FROM chat_topics WHERE goal_id=?1 AND group_id=?2 AND project_id=?3",
            params![goal.id, goal.group_id, project],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?;
    if let Some(id) = existing {
        source(c, &goal.group_id, Some(&id))?;
        return Ok(Some(id));
    }
    let name = format!(
        "目标 · {} · {}",
        goal.title.chars().take(70).collect::<String>(),
        goal.id.chars().take(8).collect::<String>()
    );
    Ok(Some(
        create(c, &goal.group_id, &project, &name, Some(&goal.id))?.id,
    ))
}

pub fn archive(c: &Connection, group: &str, id: &str, archived: bool) -> Result<(), String> {
    let changed = c.execute("UPDATE chat_topics SET archived=?3 WHERE id=?1 AND group_id=?2
        AND project_id IN (SELECT id FROM projects WHERE archived=0)
        AND (?3=0 OR (
          NOT EXISTS(SELECT 1 FROM chat_messages WHERE topic_id=?1 AND status IN ('running','streaming'))
          AND NOT EXISTS(SELECT 1 FROM tasks WHERE topic_id=?1 AND status!='done' AND COALESCE(blocked,'')!='cancelled')
          AND NOT EXISTS(SELECT 1 FROM goals WHERE goals.id=chat_topics.goal_id AND status IN ('active','paused'))
        ))",params![id,group,archived]).map_err(sql)?;
    if changed != 1 {
        return Err("请检查项目状态，先处理话题中未结束的回复、任务或目标".into());
    }
    Ok(())
}

pub fn check_message(c: &Connection, msg: &ChatMessage) -> Result<(), String> {
    source(c, &msg.group_id, msg.topic_id.as_deref())?;
    if let Some(parent) = &msg.reply_to_id {
        let valid: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM chat_messages WHERE id=?1 AND group_id=?2 AND topic_id IS ?3)",
            params![parent,msg.group_id,msg.topic_id],|r| r.get(0)).map_err(sql)?;
        if !valid {
            return Err("原消息已移除或不属于当前话题".into());
        }
    }
    Ok(())
}

pub fn bind_source(c: &Connection, task: &mut Task) -> Result<(), String> {
    let Some(mid) = task.source_message_id.as_deref() else {
        return Ok(());
    };
    if !partitioned(c) {
        return Ok(());
    }
    if let Some(message) = super::get_chat_message(c, mid)? {
        if task
            .source_group_id
            .as_deref()
            .is_some_and(|g| g != message.group_id)
        {
            return Err("来源消息与群组不匹配".into());
        }
        if let Some(topic) = source(c, &message.group_id, message.topic_id.as_deref())? {
            if task
                .project_id
                .as_ref()
                .is_some_and(|p| p != &topic.project_id)
                || task.topic_id.as_ref().is_some_and(|t| t != &topic.id)
                || (task.goal_id.is_some() && task.goal_id != topic.goal_id)
            {
                return Err("任务与来源话题所属项目或目标不符".into());
            }
            task.source_group_id = Some(message.group_id);
            task.topic_id = Some(topic.id);
            task.project_id = Some(topic.project_id);
            task.work_dir = topic.work_dir;
            if task.blocked.as_deref() == Some("pending_project") {
                task.blocked = None;
            }
            return Ok(());
        }
    }
    if task.goal_id.is_some() || task.topic_id.is_some() || task.project_id.is_some() {
        return Err("请从对应项目话题发起任务".into());
    }
    task.blocked = Some("pending_project".into());
    Ok(())
}
