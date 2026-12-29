use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{now_string, Attachment, Task};

// -------------------------------------------------------------------- tasks

/// 审查员自动打回返工的默认最大次数
pub const DEFAULT_MAX_REWORKS: i64 = 2;
/// 审查员自动打回返工的硬上限，避免无限循环
pub const MAX_REWORKS_CAP: i64 = 5;

const TASK_COLUMNS: &str = "id, title, COALESCE(description,''), status, assigned_tool, auto_run, COALESCE(context_doc_ids,'[]'), output_dir, progress, review_note, reviewed_at, COALESCE(created_at,''), COALESCE(updated_at,''), COALESCE(tags,'[]'), work_dir, COALESCE(attachments,'[]'), COALESCE(priority,0), COALESCE(depends_on,'[]'), verify_cmd, COALESCE(auto_approve,0), COALESCE(max_retries,0), COALESCE(retry_count,0), clarification_question, clarification_answer, employee_id, source_group_id, source_message_id, COALESCE(rework_count,0), COALESCE(max_reworks,2), goal_id, milestone_id, project_id, autonomy_mode, revision, blocked, source_key, topic_id, weak_depends_on, scheduled_at";

fn task_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
    let ctx: String = row.get(6)?;
    let tags: String = row.get(13)?;
    let attachments: String = row.get(15)?;
    let depends_on: String = row.get(17)?;
    Ok(Task {
        id: row.get(0)?,
        title: row.get(1)?,
        description: row.get(2)?,
        status: row.get(3)?,
        assigned_tool: row.get(4)?,
        auto_run: row.get::<_, i64>(5)? != 0,
        context_doc_ids: serde_json::from_str(&ctx).unwrap_or_default(),
        output_dir: row.get(7)?,
        progress: row.get(8)?,
        review_note: row.get(9)?,
        reviewed_at: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        tags: serde_json::from_str(&tags).unwrap_or_default(),
        work_dir: row.get(14)?,
        attachments: serde_json::from_str(&attachments).unwrap_or_default(),
        priority: row.get(16)?,
        depends_on: serde_json::from_str(&depends_on).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(17, rusqlite::types::Type::Text, Box::new(e))
        })?,
        verify_cmd: row.get(18)?,
        auto_approve: row.get::<_, i64>(19)? != 0,
        max_retries: row.get(20)?,
        retry_count: row.get(21)?,
        rework_count: row.get(27)?,
        max_reworks: row.get(28)?,
        clarification_question: row.get(22)?,
        clarification_answer: row.get(23)?,
        employee_id: row.get(24)?,
        source_group_id: row.get(25)?,
        source_message_id: row.get(26)?,
        goal_id: row.get(29)?,
        milestone_id: row.get(30)?,
        scheduled_at: row.get(38)?,
        project_id: row.get(31)?,
        autonomy_mode: row.get(32)?,
        revision: row.get(33)?,
        blocked: row.get(34)?,
        source_key: row.get(35)?,
        topic_id: row.get(36)?,
        weak_depends_on: serde_json::from_str(&row.get::<_, String>(37)?).unwrap_or_default(),
    })
}

pub fn normalize_depends_on(raw: &[String], self_id: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(sid) = self_id {
            if trimmed == sid {
                continue;
            }
        }
        if !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// 检测为 `task_id` 设置 `depends_on` 后是否会引入循环依赖（如 A → B → A）。
/// 若存在环路返回涉及环路的节点 ID 列表，否则返回 `None`。
pub fn detect_dependency_cycle(
    conn: &Connection,
    task_id: &str,
    depends_on: &[String],
) -> Result<Option<Vec<String>>, String> {
    if depends_on.is_empty() {
        return Ok(None);
    }
    let mut visited = std::collections::HashSet::new();
    let mut stack: Vec<(String, Vec<String>)> = depends_on
        .iter()
        .map(|dep| (dep.clone(), vec![task_id.to_string(), dep.clone()]))
        .collect();
    while let Some((curr, path)) = stack.pop() {
        if curr == task_id {
            return Ok(Some(path));
        }
        if !visited.insert(curr.clone()) {
            continue;
        }
        if let Some(upstream) = get_task(conn, &curr)? {
            for next_dep in upstream.depends_on {
                if next_dep == task_id {
                    let mut cycle = path;
                    cycle.push(next_dep);
                    return Ok(Some(cycle));
                }
                if !visited.contains(&next_dep) {
                    let mut next_path = path.clone();
                    next_path.push(next_dep.clone());
                    stack.push((next_dep, next_path));
                }
            }
        }
    }
    Ok(None)
}

pub fn insert_task(conn: &Connection, task: &Task) -> Result<(), String> {
    let mut scoped;
    let task = if task.source_message_id.is_some() {
        scoped = task.clone();
        super::chat_topics::bind_source(conn, &mut scoped)?;
        &scoped
    } else {
        task
    };
    let mut inherited;
    let task = if let Some(goal) = task.goal_id.as_deref() {
        let owner: Option<String> = conn
            .query_row("SELECT project_id FROM goals WHERE id=?1", [goal], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        if task.project_id.is_some() && task.project_id != owner {
            return Err("任务与目标所属项目不一致".into());
        }
        inherited = task.clone();
        inherited.project_id = owner;
        &inherited
    } else {
        task
    };
    let depends_json =
        serde_json::to_string(&normalize_depends_on(&task.depends_on, Some(&task.id)))
            .unwrap_or_else(|_| "[]".to_string());
    conn.execute(
        "INSERT INTO tasks (id, title, description, status, assigned_tool, auto_run, context_doc_ids, output_dir, progress, review_note, reviewed_at, created_at, updated_at, tags, work_dir, attachments, priority, depends_on, verify_cmd, auto_approve, max_retries, retry_count, employee_id, source_group_id, source_message_id, rework_count, max_reworks, goal_id, milestone_id,project_id,autonomy_mode,weak_depends_on,blocked,source_key,topic_id,scheduled_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32, ?33, ?34, ?35, ?36)",
        params![
            task.id,
            task.title,
            task.description,
            task.status,
            task.assigned_tool,
            if task.auto_run { 1 } else { 0 },
            serde_json::to_string(&task.context_doc_ids).unwrap_or_else(|_| "[]".to_string()),
            task.output_dir,
            task.progress,
            task.review_note,
            task.reviewed_at,
            task.created_at,
            task.updated_at,
            tags_to_json(&task.tags),
            task.work_dir,
            attachments_to_json(&task.attachments),
            task.priority.clamp(0, 2),
            depends_json,
            task.verify_cmd.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            if task.auto_approve { 1 } else { 0 },
            task.max_retries.clamp(0, 5),
            task.retry_count.max(0),
            task.employee_id,
            task.source_group_id,
            task.source_message_id,
            task.rework_count.max(0),
            task.max_reworks.clamp(0, MAX_REWORKS_CAP),
            task.goal_id.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            task.milestone_id.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            task.project_id,task.autonomy_mode,serde_json::to_string(&task.weak_depends_on).map_err(|e|e.to_string())?,task.blocked,task.source_key,task.topic_id,task.scheduled_at
        ],
    )
    .map_err(|e| format!("创建任务失败: {e}"))?;
    Ok(())
}

pub fn update_task(conn: &Connection, task: &Task) -> Result<(), String> {
    // 编辑任务等于换了一版需求，上一轮的审核结论（通过/驳回）、重试与返工计数不再成立，一并重置。
    let depends_json =
        serde_json::to_string(&normalize_depends_on(&task.depends_on, Some(&task.id)))
            .unwrap_or_else(|_| "[]".to_string());
    conn.execute(
        "UPDATE tasks SET title=?1, description=?2, assigned_tool=?3, auto_run=?4, context_doc_ids=?5, updated_at=?6, tags=?7, work_dir=?9, review_note=NULL, reviewed_at=NULL, attachments=?10, priority=?11, depends_on=?12, verify_cmd=?13, auto_approve=?14, max_retries=?15, retry_count=0, employee_id=?16, rework_count=0, max_reworks=?17, goal_id=COALESCE(goal_id,?18), milestone_id=COALESCE(milestone_id,?19), project_id=?20, autonomy_mode=?21,weak_depends_on=?22,scheduled_at=?23 WHERE id=?8",
        params![
            task.title,
            task.description,
            task.assigned_tool,
            if task.auto_run { 1 } else { 0 },
            serde_json::to_string(&task.context_doc_ids).unwrap_or_else(|_| "[]".to_string()),
            now_string(),
            tags_to_json(&task.tags),
            task.id,
            task.work_dir,
            attachments_to_json(&task.attachments),
            task.priority.clamp(0, 2),
            depends_json,
            task.verify_cmd.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            if task.auto_approve { 1 } else { 0 },
            task.max_retries.clamp(0, 5),
            task.employee_id,
            task.max_reworks.clamp(0, MAX_REWORKS_CAP),
            task.goal_id.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            task.milestone_id.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            task.project_id,task.autonomy_mode,serde_json::to_string(&task.weak_depends_on).map_err(|e|e.to_string())?,task.scheduled_at
        ],
    )
    .map_err(|e| format!("更新任务失败: {e}"))?;
    Ok(())
}

/// 校验和报告不受展示分页限制。
pub fn all_goal_tasks(conn: &Connection, goal_id: &str) -> Result<Vec<Task>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {TASK_COLUMNS} FROM tasks WHERE goal_id=?1 ORDER BY created_at,id"
        ))
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([goal_id], task_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 按长期目标 ID 查询直接关联的子任务列表（优先返回进行中/待办/待审核，其次最近更新）
pub fn list_tasks_by_goal(
    conn: &Connection,
    goal_id: &str,
    limit: i64,
) -> Result<Vec<Task>, String> {
    let gid = goal_id.trim();
    if gid.is_empty() {
        return Ok(Vec::new());
    }
    let cap = limit.clamp(1, 200);
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM tasks WHERE goal_id = ?1 ORDER BY CASE status WHEN 'running' THEN 0 WHEN 'waiting_review' THEN 1 WHEN 'todo' THEN 2 WHEN 'failed' THEN 3 ELSE 4 END, priority DESC, updated_at DESC LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![gid, cap], task_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 失败或验收未通过时递增重试计数，并把原因写入 review_note，状态退回 todo 等候自动重跑
pub fn increment_task_retry(conn: &Connection, id: &str, reason: &str) -> Result<i64, String> {
    let now = now_string();
    let changed=conn.execute(
        "UPDATE tasks SET status='todo', progress=0, retry_count=COALESCE(retry_count,0)+1, review_note=?1, reviewed_at=?2, updated_at=?2 WHERE id=?3 AND status IN ('todo','running') AND blocked IS NULL AND clarification_question IS NULL",
        params![reason, now, id],
    )
    .map_err(|e| format!("更新任务重试状态失败: {e}"))?;
    if changed != 1 {
        return Err("任务已变化，未入队重试".into());
    }
    let count: i64 = conn
        .query_row(
            "SELECT COALESCE(retry_count,0) FROM tasks WHERE id=?1",
            params![id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(count)
}

/// 若任务绑定了长期目标（`goal_id`），在关键生命周期变更时自动向 `goal_events` 写入一条事件供事件驱动引擎消费。
fn emit_goal_event_for_task(conn: &Connection, task_id: &str, event_type: &str, detail: &str) {
    let Ok(Some((goal_id, milestone_id, title))) = conn
        .query_row(
            "SELECT goal_id, milestone_id, title FROM tasks WHERE id = ?1",
            params![task_id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
    else {
        return;
    };
    let Some(gid) = goal_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let payload = serde_json::json!({
        "title": title,
        "milestoneId": milestone_id,
        "detail": detail.chars().take(240).collect::<String>(),
    })
    .to_string();
    let _ = super::goals::record_goal_event(conn, gid, event_type, Some(task_id), &payload);
}

/// AI 发起澄清请求：保存问题并将任务置为 waiting_review 等待人工回复
pub fn set_task_clarification_question(
    conn: &Connection,
    id: &str,
    question: &str,
) -> Result<(), String> {
    let now = now_string();
    let note = format!("[等待人工澄清] {}", question.trim());
    conn.execute(
        "UPDATE tasks SET status='waiting_review', clarification_question=?1, review_note=?2, reviewed_at=?3, updated_at=?3 WHERE id=?4",
        params![question.trim(), note, now, id],
    )
    .map_err(|e| format!("写入澄清问题失败: {e}"))?;
    emit_goal_event_for_task(conn, id, "task_clarification", question.trim());
    Ok(())
}

/// 用户回复澄清问题：清空挂起问题、写入回复并重置为 todo 等待继续执行
pub fn answer_task_clarification(conn: &Connection, id: &str, answer: &str) -> Result<(), String> {
    let now = now_string();
    let note = format!("人工澄清回复：{}", answer.trim());
    let changed=conn.execute(
        "UPDATE tasks SET status='todo', progress=0, clarification_question=NULL, clarification_answer=?1, review_note=?2, reviewed_at=?3, updated_at=?3 WHERE id=?4 AND status='waiting_review' AND clarification_question IS NOT NULL",
        params![answer.trim(), note, now, id],
    )
    .map_err(|e| format!("保存澄清回复失败: {e}"))?;
    if changed != 1 {
        return Err("问题已处理或任务状态已变化，请刷新".into());
    }
    Ok(())
}

/// 只写附件清单：附件可能在表单落库前后被单独增删，避免整条任务被旧快照覆盖
pub fn set_task_attachments(
    conn: &Connection,
    id: &str,
    attachments: &[Attachment],
) -> Result<(), String> {
    conn.execute(
        "UPDATE tasks SET attachments=?1, updated_at=?2 WHERE id=?3",
        params![attachments_to_json(attachments), now_string(), id],
    )
    .map_err(|e| format!("更新任务附件失败: {e}"))?;
    Ok(())
}

fn attachments_to_json(items: &[Attachment]) -> String {
    serde_json::to_string(items).unwrap_or_else(|_| "[]".to_string())
}

pub fn apply_review(conn: &Connection, id: &str, approved: bool, note: &str) -> Result<(), String> {
    let now = now_string();
    let changed = conn
        .execute(
            "UPDATE tasks SET status=?1, progress=?2, review_note=?3, reviewed_at=?4, updated_at=?4
         WHERE id=?5 AND status='waiting_review' AND clarification_question IS NULL",
            params![
                if approved { "done" } else { "todo" },
                if approved { 100 } else { 0 },
                note,
                now,
                id
            ],
        )
        .map_err(|e| format!("审核任务失败: {e}"))?;
    if changed != 1 {
        return Err("任务尚待澄清或审核状态已变化，请刷新".into());
    }
    notify_goal(conn, id);

    Ok(())
}

pub fn auto_complete(conn: &Connection, id: &str, note: &str) -> Result<(), String> {
    let changed=conn.execute("UPDATE tasks SET status='done',progress=100,review_note=?1,reviewed_at=?2,updated_at=?2 WHERE id=?3 AND status='running' AND auto_approve=1 AND clarification_question IS NULL",params![note,now_string(),id]).map_err(|e|e.to_string())?;
    if changed != 1 {
        return Err("任务状态变化，自动验收已失效".into());
    }
    notify_goal(conn, id);
    Ok(())
}

/// 仅回写审查备注与时间，不改变任务当前状态（用于代码审查数字员工提交审查报告供人工拍板）
pub fn set_task_review_note(conn: &Connection, id: &str, note: &str) -> Result<(), String> {
    let now = now_string();
    conn.execute(
        "UPDATE tasks SET review_note=?1, reviewed_at=?2, updated_at=?2 WHERE id=?3",
        params![note, now, id],
    )
    .map_err(|e| format!("写入审查备注失败: {e}"))?;
    Ok(())
}

/// 审查员打回任务并重新入队：递增 rework_count、重置状态为 todo（可选开启 auto_run 供自动重跑）、写入打回原因
pub fn requeue_task_for_rework(
    conn: &Connection,
    id: &str,
    note: &str,
    enable_auto_run: bool,
) -> Result<i64, String> {
    let now = now_string();
    if get_task(conn, id)?
        .is_some_and(|t| t.clarification_question.is_some() || t.blocked.is_some())
    {
        return Err("请先处理澄清或阻塞事项".into());
    }
    if enable_auto_run {
        conn.execute(
            "UPDATE tasks SET status='todo', progress=0, auto_run=1, rework_count=COALESCE(rework_count,0)+1, review_note=?1, reviewed_at=?2, updated_at=?2 WHERE id=?3",
            params![note, now, id],
        )
    } else {
        conn.execute(
            "UPDATE tasks SET status='todo', progress=0, rework_count=COALESCE(rework_count,0)+1, review_note=?1, reviewed_at=?2, updated_at=?2 WHERE id=?3",
            params![note, now, id],
        )
    }
    .map_err(|e| format!("打回返工入队失败: {e}"))?;
    let count: i64 = conn
        .query_row(
            "SELECT COALESCE(rework_count,0) FROM tasks WHERE id=?1",
            params![id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(count)
}

/// 审查返工次数达到上限时升级为人工介入：保持 waiting_review、关闭 auto_run 避免死循环并写入升级说明
pub fn escalate_task_rework_limit(conn: &Connection, id: &str, note: &str) -> Result<(), String> {
    let now = now_string();
    conn.execute(
        "UPDATE tasks SET status='waiting_review', auto_run=0, review_note=?1, reviewed_at=?2, updated_at=?2 WHERE id=?3",
        params![note, now, id],
    )
    .map_err(|e| format!("写入返工上限升级说明失败: {e}"))?;
    emit_goal_event_for_task(conn, id, "task_escalated", note);
    Ok(())
}

pub fn auto_pending(c: &Connection) -> Result<Vec<Task>, String> {
    let mut stmt=c.prepare(&format!("SELECT {TASK_COLUMNS} FROM tasks WHERE status='todo' AND blocked IS NULL AND auto_run=1 ORDER BY priority DESC,created_at,id")).map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([], task_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn pending_tasks(conn: &Connection, limit: i64) -> Result<Vec<Task>, String> {
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM tasks WHERE status = 'todo' AND blocked IS NULL AND project_id IS NULL ORDER BY priority DESC, created_at ASC LIMIT ?1"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit], task_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_task(conn: &Connection, id: &str) -> Result<Option<Task>, String> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?1");
    conn.query_row(&sql, params![id], task_from_row)
        .optional()
        .map_err(|e| e.to_string())
}

fn notify_goal(conn: &Connection, id: &str) {
    if conn
        .query_row(
            "SELECT goal_id IS NOT NULL FROM tasks WHERE id=?1",
            [id],
            |r| r.get::<_, bool>(0),
        )
        .unwrap_or(false)
    {
        crate::goal_engine::WAKE.notify_one();
    }
}

pub fn set_task_status(
    conn: &Connection,
    id: &str,
    status: &str,
    progress: Option<i64>,
) -> Result<(), String> {
    let now = now_string();
    match progress {
        Some(p) => conn.execute(
            "UPDATE tasks SET status=?1, progress=?2, updated_at=?3 WHERE id=?4",
            params![status, p, now, id],
        ),
        None => conn.execute(
            "UPDATE tasks SET status=?1, updated_at=?2 WHERE id=?3",
            params![status, now, id],
        ),
    }
    .map_err(|e| format!("更新任务状态失败: {e}"))?;
    if matches!(status, "done" | "failed" | "waiting_review") {
        notify_goal(conn, id);
    }
    Ok(())
}

pub fn set_task_progress(conn: &Connection, id: &str, progress: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE tasks SET progress=?1, updated_at=?2 WHERE id=?3",
        params![progress, now_string(), id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_task_dispatch(
    conn: &Connection,
    id: &str,
    assigned_tool: &str,
    output_dir: &str,
) -> Result<(), String> {
    let changed=conn.execute(
        "UPDATE tasks SET status='running', assigned_tool=?1, output_dir=?2, progress=5, updated_at=?3 WHERE id=?4 AND status IN ('todo','failed') AND blocked IS NULL AND clarification_question IS NULL",
        params![assigned_tool, output_dir, now_string(), id],
    )
    .map_err(|e| format!("更新任务派发信息失败: {e}"))?;
    if changed != 1 {
        return Err("任务已运行或状态已变化".into());
    }
    Ok(())
}

/// MCP 领取任务：带状态条件的原子更新，返回受影响行数，0 表示领取失败
pub fn claim_task_for_mcp(conn: &Connection, id: &str, output_dir: &str) -> Result<usize, String> {
    conn.execute(
        "UPDATE tasks SET status='running', assigned_tool='mcp', output_dir=?1, progress=5, updated_at=?2
         WHERE id=?3 AND status='todo'",
        params![output_dir, now_string(), id],
    )
    .map_err(|e| format!("领取任务失败: {e}"))
}

pub fn set_task_output_dir(conn: &Connection, id: &str, output_dir: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE tasks SET output_dir=?1, updated_at=?2 WHERE id=?3",
        params![output_dir, now_string(), id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn delete_task(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM tasks WHERE id=?1", params![id])
        .map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM task_runs WHERE task_id=?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ----------------------------------------------------------------- 任务分页

/// 任务分页结果：`total` 是过滤后的总数，界面据此提示「还有更多」；
/// `statusCounts` 不受关键词影响，供状态标签展示真实的全量计数。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskPage {
    pub items: Vec<Task>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
    pub status_counts: StatusCounts,
    /// 全量工作目录分布，供界面按目录分类筛选
    pub work_dirs: Vec<WorkDirCount>,
}

/// 本地工作目录及其任务数；`path` 为 None 表示未指定目录
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkDirCount {
    pub path: Option<String>,
    pub count: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusCounts {
    pub all: i64,
    pub todo: i64,
    pub running: i64,
    pub waiting_review: i64,
    /// 仅统计 `done`。失败是独立结局，不能并进已完成，否则用户会以为失败的活干完了。
    pub closed: i64,
    /// 仅统计 `failed`，单独一个标签，便于快速捞出需要重跑的任务。
    pub failed: i64,
}

/// 全量状态计数：标签上的数字必须是全库真实值，
/// 不能只统计当前已加载的那一页，否则用户会以为任务丢了。
pub fn task_status_counts(conn: &Connection) -> Result<StatusCounts, String> {
    let mut counts = StatusCounts::default();
    let mut stmt = conn
        .prepare("SELECT status, COUNT(*) FROM tasks GROUP BY status")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (status, count) = row.map_err(|e| e.to_string())?;
        counts.all += count;
        // 逐个状态显式匹配：新增状态时不会被兜底分支悄悄算进「已完成」
        match status.as_str() {
            "todo" => counts.todo += count,
            "running" => counts.running += count,
            "waiting_review" => counts.waiting_review += count,
            "failed" => counts.failed += count,
            "done" => counts.closed += count,
            // 历史库里可能残留未知状态，归入已结束以保证 all == 各项之和
            _ => counts.closed += count,
        }
    }
    Ok(counts)
}

/// 单次最多返回的任务数，防止误传超大 limit 卡住界面
pub const TASK_PAGE_MAX: i64 = 500;

/// 工作目录筛选的哨兵值：只看未指定目录的任务
pub const WORK_DIR_UNASSIGNED: &str = "__none__";

/// 全量工作目录分布，按任务数倒序；未指定目录的任务合并为一条（path = None）
pub fn task_work_dir_counts(conn: &Connection) -> Result<Vec<WorkDirCount>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT work_dir, COUNT(*) FROM tasks
             GROUP BY work_dir
             ORDER BY COUNT(*) DESC, work_dir ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            let path: Option<String> = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((path, count))
        })
        .map_err(|e| e.to_string())?;

    let mut assigned = Vec::new();
    let mut unassigned = 0i64;
    for row in rows {
        let (path, count) = row.map_err(|e| e.to_string())?;
        match path {
            Some(p) if !p.trim().is_empty() => assigned.push(WorkDirCount {
                path: Some(p),
                count,
            }),
            _ => unassigned += count,
        }
    }
    if unassigned > 0 {
        assigned.push(WorkDirCount {
            path: None,
            count: unassigned,
        });
    }
    Ok(assigned)
}

/// 分页 + 关键词 + 状态 + 工作目录过滤的任务列表。
/// 关键词命中标题、描述、工具 key；`status = "closed"` 只表示已完成（`done`），
/// 失败的任务用 `status = "failed"` 单独筛选；
/// `work_dir = "__none__"` 表示只看未指定目录的任务。
pub fn search_tasks(
    conn: &Connection,
    keyword: Option<&str>,
    status: Option<&str>,
    work_dir: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<TaskPage, String> {
    let limit = limit.clamp(1, TASK_PAGE_MAX);
    let offset = offset.max(0);
    let kw = keyword.unwrap_or("").trim();
    let pattern = if kw.is_empty() {
        None
    } else {
        let escaped = kw
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        Some(format!("%{escaped}%"))
    };
    let work_dir = work_dir.map(str::trim).filter(|s| !s.is_empty());

    const WHERE_CLAUSE: &str = "
        WHERE (?1 IS NULL
               OR (?1 = 'closed' AND status = 'done')
               OR status = ?1)
          AND (?2 IS NULL
               OR id LIKE ?2 ESCAPE '\\' OR title LIKE ?2 ESCAPE '\\'
               OR COALESCE(description,'') LIKE ?2 ESCAPE '\\'
               OR COALESCE(assigned_tool,'') LIKE ?2 ESCAPE '\\')
          AND (?3 IS NULL
               OR (?3 = '__none__' AND (work_dir IS NULL OR work_dir = ''))
               OR work_dir = ?3)";

    let total: i64 = conn
        .query_row(
            &format!("SELECT COUNT(*) FROM tasks {WHERE_CLAUSE}"),
            params![status, pattern, work_dir],
            |row| row.get(0),
        )
        .map_err(|e| format!("统计任务失败: {e}"))?;

    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM tasks {WHERE_CLAUSE} ORDER BY created_at DESC, rowid DESC LIMIT ?4 OFFSET ?5"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(
            params![status, pattern, work_dir, limit, offset],
            task_from_row,
        )
        .map_err(|e| e.to_string())?;
    let items = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let status_counts = task_status_counts(conn)?;
    let work_dirs = task_work_dir_counts(conn)?;

    Ok(TaskPage {
        items,
        total,
        limit,
        offset,
        status_counts,
        work_dirs,
    })
}

/// 按与任务列表一致的过滤条件导出全部匹配任务（不受 500 条分页上限限制）
pub fn list_tasks_for_export(
    conn: &Connection,
    keyword: Option<&str>,
    status: Option<&str>,
    work_dir: Option<&str>,
) -> Result<Vec<Task>, String> {
    let kw = keyword.unwrap_or("").trim();
    let pattern = if kw.is_empty() {
        None
    } else {
        let escaped = kw
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        Some(format!("%{escaped}%"))
    };
    let status = status
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all");
    let work_dir = work_dir.map(str::trim).filter(|s| !s.is_empty());

    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM tasks
         WHERE (?1 IS NULL
                OR (?1 = 'closed' AND status = 'done')
                OR status = ?1)
           AND (?2 IS NULL
                OR id LIKE ?2 ESCAPE '\\' OR title LIKE ?2 ESCAPE '\\'
                OR COALESCE(description,'') LIKE ?2 ESCAPE '\\'
                OR COALESCE(assigned_tool,'') LIKE ?2 ESCAPE '\\')
           AND (?3 IS NULL
                OR (?3 = '__none__' AND (work_dir IS NULL OR work_dir = ''))
                OR work_dir = ?3)
         ORDER BY created_at DESC, rowid DESC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![status, pattern, work_dir], task_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取待导出任务失败: {e}"))
}

// ---------------------------------------------------------------- 任务标签

/// 单个标签名的最大字符数
pub const TAG_MAX_LEN: usize = 16;
/// 单个任务最多可挂的标签数
pub const TASK_TAG_MAX: usize = 6;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagInfo {
    pub name: String,
    /// 当前挂在该标签下的任务数（含未完成的）
    pub task_count: i64,
}

fn parse_tag_list(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

fn tags_to_json(tags: &[String]) -> String {
    serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_string())
}

/// 规范化单个标签名：去空白、去掉手误输入的 `#` 前缀、限制长度
pub fn normalize_tag(raw: &str) -> Result<String, String> {
    let name = raw.trim().trim_start_matches('#').trim().to_string();
    if name.is_empty() {
        return Err("标签名不能为空".to_string());
    }
    if name.chars().count() > TAG_MAX_LEN {
        return Err(format!("标签「{name}」超过 {TAG_MAX_LEN} 个字符"));
    }
    if name.chars().any(char::is_control) {
        return Err("标签名不能包含控制字符".to_string());
    }
    Ok(name)
}

/// 规范化任务上的标签集合：逐个规范化、去重、限制数量
pub fn normalize_tags(raw: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw {
        if item.trim().is_empty() {
            continue;
        }
        let name = normalize_tag(item)?;
        if out.iter().any(|existing| existing == &name) {
            continue;
        }
        if out.len() >= TASK_TAG_MAX {
            return Err(format!("单个任务最多挂 {TASK_TAG_MAX} 个标签"));
        }
        out.push(name);
    }
    Ok(out)
}

/// 列出全部标签：注册表里的标签 + 历史任务上出现过的标签，按使用量倒序
pub fn list_tags(conn: &Connection) -> Result<Vec<TagInfo>, String> {
    let mut counts: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT name FROM tags")
            .map_err(|e| e.to_string())?;
        let names = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for name in names {
            counts.entry(name.map_err(|e| e.to_string())?).or_insert(0);
        }
    }
    {
        let mut stmt = conn
            .prepare("SELECT COALESCE(tags,'[]') FROM tasks")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for raw in rows {
            for tag in parse_tag_list(&raw.map_err(|e| e.to_string())?) {
                *counts.entry(tag).or_insert(0) += 1;
            }
        }
    }
    let mut items: Vec<TagInfo> = counts
        .into_iter()
        .map(|(name, task_count)| TagInfo { name, task_count })
        .collect();
    // 常用标签排前面，同数量按名称排序，保证列表顺序稳定
    items.sort_by(|a, b| b.task_count.cmp(&a.task_count).then(a.name.cmp(&b.name)));
    Ok(items)
}

/// 新建标签。同名标签已存在时直接返回已有记录，方便表单里反复输入。
pub fn create_tag(conn: &Connection, raw: &str) -> Result<TagInfo, String> {
    let name = normalize_tag(raw)?;
    conn.execute(
        "INSERT OR IGNORE INTO tags (name, created_at) VALUES (?1, ?2)",
        params![name, now_string()],
    )
    .map_err(|e| format!("创建标签失败: {e}"))?;
    let task_count = count_tasks_with_tag(conn, &name)?;
    Ok(TagInfo { name, task_count })
}

fn count_tasks_with_tag(conn: &Connection, name: &str) -> Result<i64, String> {
    let mut stmt = conn
        .prepare("SELECT COALESCE(tags,'[]') FROM tasks")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    let mut count = 0;
    for raw in rows {
        if parse_tag_list(&raw.map_err(|e| e.to_string())?)
            .iter()
            .any(|tag| tag == name)
        {
            count += 1;
        }
    }
    Ok(count)
}

/// 删除标签：同时从所有任务的标签数组中移除，返回受影响的任务数
pub fn delete_tag(conn: &Connection, raw: &str) -> Result<i64, String> {
    let name = normalize_tag(raw)?;
    conn.execute_batch("BEGIN IMMEDIATE;")
        .map_err(|e| format!("开启事务失败: {e}"))?;
    let result = (|| -> Result<i64, String> {
        conn.execute("DELETE FROM tags WHERE name = ?1", params![name])
            .map_err(|e| format!("删除标签失败: {e}"))?;
        let rows: Vec<(String, String)> = {
            let mut stmt = conn
                .prepare("SELECT id, COALESCE(tags,'[]') FROM tasks")
                .map_err(|e| e.to_string())?;
            let mapped = stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(|e| e.to_string())?;
            mapped
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        let now = now_string();
        let mut touched = 0i64;
        for (id, raw_tags) in rows {
            let mut tags = parse_tag_list(&raw_tags);
            if !tags.iter().any(|tag| tag == &name) {
                continue;
            }
            tags.retain(|tag| tag != &name);
            conn.execute(
                "UPDATE tasks SET tags = ?1, updated_at = ?2 WHERE id = ?3",
                params![tags_to_json(&tags), now, id],
            )
            .map_err(|e| format!("更新任务标签失败: {e}"))?;
            touched += 1;
        }
        Ok(touched)
    })();
    match result {
        Ok(touched) => {
            conn.execute_batch("COMMIT;")
                .map_err(|e| format!("提交事务失败: {e}"))?;
            Ok(touched)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
}
