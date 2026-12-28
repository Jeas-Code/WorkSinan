use super::*;
use rusqlite::OptionalExtension;
use serde_json::Value;

pub fn active(c: &Connection, id: &str) -> Result<Goal, String> {
    if !super::handoff::local(c, id)? {
        return Err("本机没有调度权".into());
    }
    let g = db::get_goal(c, id)?.ok_or("目标已被删除")?;
    if g.status != "active" {
        return Err("目标已暂停或结束".into());
    }
    Ok(g)
}
pub fn revision(c: &Connection, id: &str) -> Result<i64, String> {
    c.query_row(
        "SELECT COALESCE(MAX(version),0) FROM goal_policies WHERE goal_id=?1",
        [id],
        |r| r.get(0),
    )
    .map_err(sql)
}
pub fn approve(c: &Connection, g: &Goal) -> Result<i64, String> {
    if g.status != "active" || g.planning_phase != "awaiting_approval" {
        return Err("只能批准活跃的待审批计划".into());
    }
    let ms = db::list_goal_milestones(c, &g.id)?;
    if ms.is_empty() || ms.iter().any(|m| m.acceptance_criteria.trim().is_empty()) {
        return Err("请先列出里程碑及逐项验收标准".into());
    }
    if let Some(limit) = g.total_token_budget {
        if g.total_tokens_used >= limit {
            return Err("总预算不高于已用量，请先调整预算".into());
        }
        super::recommend::validate_team(c, g, &ms, true)?;
    }
    let version = revision(c, &g.id)? + 1;
    let scope = members(c, g)?;
    for m in &ms {
        if m.owner_employee_id
            .as_ref()
            .is_some_and(|id| !scope.contains(id))
            || m.reviewer_employee_id
                .as_ref()
                .is_some_and(|id| !scope.contains(id) || Some(id) == m.owner_employee_id.as_ref())
        {
            return Err(format!("{} 的责任岗位不可用或与审核岗位冲突", m.title));
        }
    }
    if !scope.contains(&g.owner_employee_id) {
        return Err("负责人不在当前可用员工范围".into());
    }
    c.execute("INSERT INTO goal_policies(goal_id,version,snapshot,approved_at) VALUES(?1,?2,?3,?4)",params![g.id,version,json!({"goal":g,"milestones":ms,"members":scope,"rules":super::evidence::rules(c,&g.id)?}).to_string(),db::now_string()]).map_err(sql)?;
    Ok(version)
}
pub fn members(c: &Connection, g: &Goal) -> Result<Vec<String>, String> {
    let group = db::get_chat_group(c, &g.group_id)?.ok_or("目标群组不存在")?;
    Ok(db::list_employees(c, true)?
        .into_iter()
        .filter(|e| e.enabled && (group.member_ids.is_empty() || group.member_ids.contains(&e.id)))
        .map(|e| e.id)
        .collect())
}
pub fn admission(c: &Connection, t: &Task) -> Result<(), String> {
    let Some(id) = t.goal_id.as_deref() else {
        if t.milestone_id.is_some() {
            return Err("缺少里程碑所属目标".into());
        }
        return Ok(());
    };
    let g = active(c, id)?;
    if g.planning_phase != "executing" {
        return Err("目标尚未获批执行或正在终验".into());
    }
    if db::is_goal_token_budget_exceeded(&g, &db::today_date_string()) {
        return Err(g.budget_notice().into());
    }
    if let Some(mid) = &t.milestone_id {
        let ms = db::get_goal_milestone(c, mid)?.ok_or("阶段不存在")?;
        let review = ms.review_task_id.as_ref() == Some(&t.id);
        if ms.goal_id != id
            || (if review {
                ms.status != "verifying"
            } else {
                ms.status != "in_progress"
            })
        {
            return Err("阶段未就绪或归属错误".into());
        }
        if review && t.employee_id.is_none() {
            return Err("缺少审核人".into());
        }
    } else if !db::list_goal_milestones(c, id)?.is_empty() {
        return Err("请将任务分配到目标阶段".into());
    }
    if let Some(person) = &t.employee_id {
        if !db::get_employee(c, person)?.is_some_and(|e| e.enabled) {
            return Err("岗位已停用".into());
        }
    }
    let snapshot: Option<String> = c
        .query_row(
            "SELECT snapshot FROM goal_policies WHERE goal_id=?1 ORDER BY version DESC LIMIT 1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?;
    if let Some(s) = snapshot {
        if t.employee_id
            .as_ref()
            .is_none_or(|eid| !members(c, &g).is_ok_and(|ids| ids.contains(eid)))
        {
            return Err("执行岗位已不属于当前目标团队".into());
        }
        let p: Value = serde_json::from_str(&s).map_err(|e| e.to_string())?;
        if !p["members"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|x| x.as_str() == t.employee_id.as_deref()))
        {
            return Err("任务未指定获批员工".into());
        }
        let review = t
            .milestone_id
            .as_deref()
            .map(|m| db::get_goal_milestone(c, m))
            .transpose()?
            .flatten()
            .is_some_and(|m| m.review_task_id.as_ref() == Some(&t.id));
        if !review
            && t.work_dir.is_some()
            && t.work_dir != g.work_dir
            && t.work_dir != db::get_chat_group(c, &g.group_id)?.and_then(|x| x.default_work_dir)
        {
            return Err("工作目录超出目标授权范围".into());
        }
    }
    for dep in &t.depends_on {
        if !db::get_task(c, dep)?.is_some_and(|d| d.status == "done" && d.goal_id == t.goal_id) {
            return Err("前置任务未就绪或跨目标".into());
        }
    }
    Ok(())
}

pub fn decision(c: &Connection, id: &str, reason: &str) -> Result<String, String> {
    active(c, id)?;
    if reason.trim().is_empty() {
        return Err("请填写决策事项".into());
    }
    let version = revision(c, id)?;
    let key = uuid::Uuid::new_v4().to_string();
    c.execute("INSERT OR IGNORE INTO goal_decisions(id,goal_id,version,reason,created_at) VALUES (?1,?2,?3,?4,?5)",params![key,id,version,reason,db::now_string()]).map_err(sql)?;
    c.query_row("SELECT id FROM goal_decisions WHERE goal_id=?1 AND version=?2 AND reason=?3 AND answer IS NULL",params![id,version,reason],|r|r.get(0)).map_err(sql)
}

/// A human approval is valid only for the exact draft shown in the confirmation dialog.
pub fn draft_version(c: &Connection, g: &Goal) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let draft = json!([
        g.title,
        g.description,
        g.success_criteria,
        g.group_id,
        g.owner_employee_id,
        g.status,
        g.planning_phase,
        g.work_dir,
        g.daily_turn_budget,
        g.daily_token_budget,
        g.total_token_budget,
        g.max_hops,
        g.schedule_kind,
        g.schedule_value,
        db::list_goal_milestones(c, &g.id)?,
        super::evidence::rules(c, &g.id)?,
        db::get_chat_group(c, &g.group_id)?,
        members(c, g)?,
        revision(c, &g.id)?
    ]);
    use std::fmt::Write;
    let mut fingerprint = String::with_capacity(64);
    for b in Sha256::digest(draft.to_string().as_bytes()) {
        let _ = write!(fingerprint, "{b:02x}");
    }
    Ok(fingerprint)
}
