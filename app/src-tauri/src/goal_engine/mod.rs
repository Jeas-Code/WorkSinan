//! Shared invariants for interactive, scheduled and externally claimed work.
pub(crate) static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
pub mod handoff;
pub mod planner;
pub mod policy;
pub mod recommend;
use crate::db::{self, Goal, GoalMilestone, Task};
use rusqlite::{params, Connection};
use serde_json::json;

pub(super) fn sql(e: rusqlite::Error) -> String {
    e.to_string()
}

pub fn queue_review(
    conn: &Connection,
    goal: &Goal,
    m: &GoalMilestone,
    t: &Task,
) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(sql)?;
    let current = db::get_goal_milestone(&tx, &m.id)?.ok_or("里程碑不存在")?;
    if current.status != "in_progress"
        || current.updated_at != m.updated_at
        || !db::get_goal(&tx, &goal.id)?
            .is_some_and(|g| g.status == "active" && g.planning_phase == "executing")
    {
        return Err("里程碑或目标状态已变化".into());
    }
    db::insert_task(&tx, t)?;
    db::set_goal_milestone_review_task(&tx, &m.id, Some(&t.id))?;
    db::update_goal_milestone_status(&tx, &m.id, "verifying", None)?;
    db::record_goal_event(&tx,&goal.id,"milestone_review_requested",Some(&t.id),
        &json!({"milestoneId":m.id,"seq":m.seq,"title":m.title,"reviewTaskId":t.id,"reviewerEmployeeId":t.employee_id}).to_string())?;
    tx.commit().map_err(sql)
}

pub fn block_review(c: &Connection, m: &GoalMilestone, reason: &str) {
    if db::get_goal_milestone(c, &m.id)
        .ok()
        .flatten()
        .is_some_and(|v| v.status == "in_progress" && v.updated_at == m.updated_at)
        && db::update_goal_milestone_status(c, &m.id, "blocked", Some(reason)).is_ok()
    {
        let _ = db::record_goal_event(
            c,
            &m.goal_id,
            "milestone_verify_failed",
            None,
            &json!({"milestoneId":m.id,"title":m.title,"reason":reason}).to_string(),
        );
    }
}

pub fn progress_times(c: &Connection, g: &Goal) -> Vec<String> {
    let tasks = db::all_goal_tasks(c, &g.id).unwrap_or_default();
    if db::is_goal_token_budget_exceeded(g, &db::today_date_string()) {
        return Vec::new();
    }
    let mut times: Vec<_> = tasks
        .iter()
        .filter(|t| {
            matches!(
                t.status.as_str(),
                "todo" | "running" | "waiting_review" | "failed"
            ) && t.clarification_question.is_none()
        })
        .map(|t| {
            c.query_row(
                "SELECT changed_at FROM goal_progress WHERE task_id=?1",
                [&t.id],
                |r| r.get(0),
            )
            .unwrap_or_else(|_| t.created_at.clone())
        })
        .collect();
    if times.is_empty() && !tasks.iter().any(|t| t.clarification_question.is_some()) {
        let ms = db::list_goal_milestones(c, &g.id).unwrap_or_default();
        let rows =
            evidence::assessments(c, &g.id, chrono::Local::now().date_naive()).unwrap_or_default();
        if !ms.is_empty()
            && ms.iter().filter(|m| m.status != "completed").all(|m| {
                m.status == "in_progress"
                    && rows.iter().any(|a| {
                        a["rule"]["milestoneId"] == m.id
                            && matches!(a["status"].as_str(), Some("operating" | "observing"))
                    })
            })
        {
            return Vec::new();
        }
        times.push(
            tasks
                .iter()
                .map(|t| &t.updated_at)
                .chain(ms.iter().map(|m| &m.updated_at))
                .max()
                .unwrap_or(&g.created_at)
                .clone(),
        );
    }
    times
}

pub fn check_final(c: &Connection, id: &str) -> Result<(), String> {
    let g = db::get_goal(c, id)?.ok_or("目标不存在")?;
    if g.status != "active" || g.planning_phase != "verifying" {
        return Err("请在所有里程碑完成后进行整体验收".into());
    }
    let details = board(c, id)?;
    if details["decisions"]
        .as_array()
        .is_some_and(|ds| !ds.is_empty())
    {
        return Err("仍有未回复的决策".into());
    }
    if details["assessments"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|r| r["status"] != "met"))
    {
        return Err("验收项尚未全部达成，请检查有效证据、指标或运营期次".into());
    }
    let stages = db::list_goal_milestones(c, id)?;
    let tasks = db::all_goal_tasks(c, id)?;
    if stages.is_empty() || stages.iter().any(|m| m.status != "completed") {
        return Err("仍有里程碑未通过验收".into());
    }
    if tasks
        .iter()
        .any(|t| crate::knowledge::conditional(c, &t.id))
    {
        return Err("有条件交付仍需补证并复核".into());
    }
    if tasks.iter().any(|t| t.status != "done") {
        return Err("仍有未完成或未复核的任务".into());
    }
    for m in stages {
        if !tasks.iter().any(|t| {
            t.milestone_id.as_deref() == Some(&m.id)
                && !t.tags.iter().any(|tag| tag == "milestone-review")
        }) {
            return Err(format!("{} 缺少交付任务", m.title));
        }
        if (m.require_review||m.reviewer_employee_id.is_some()) && !c.query_row("SELECT EXISTS(SELECT 1 FROM goal_events WHERE goal_id=?1 AND source_task_id=?2 AND event_type='milestone_verified')",params![id,m.review_task_id],|r|r.get::<_,bool>(0)).map_err(sql)? {
            return Err(format!("{} 缺少独立复核记录",m.title))
        }
        if policy::revision(c, id)? > 0 && !evidence::unchanged(c, &m)? {
            return Err(format!("{} 的交付版本发生变化，需重新验收", m.title));
        }
        if m.baseline_artifacts.is_empty()
            || m.baseline_artifacts
                .iter()
                .any(|a| !std::fs::metadata(&a.path).is_ok_and(|f| f.is_file() && f.len() > 0))
        {
            return Err(format!("{} 缺少有效交付文件", m.title));
        }
    }
    if !db::list_conflict_tickets_for_goal(c, Some(id), Some("open"), 1)?.is_empty() {
        return Err("请先处理未决事实冲突".into());
    }
    Ok(())
}
pub mod evidence;

pub fn board(c: &Connection, id: &str) -> Result<serde_json::Value, String> {
    let mut q=c.prepare("SELECT id,version,reason,created_at FROM goal_decisions WHERE goal_id=?1 AND answer IS NULL AND version=(SELECT COALESCE(MAX(version),0) FROM goal_policies WHERE goal_id=?1) ORDER BY created_at").map_err(sql)?;
    let rows=q.query_map([id],|r|Ok(json!({"id":r.get::<_,String>(0)?,"version":r.get::<_,i64>(1)?,"reason":r.get::<_,String>(2)?,"createdAt":r.get::<_,String>(3)?}))).map_err(sql)?;
    let items = rows.collect::<Result<Vec<_>, _>>().map_err(sql)?;
    let assessments = evidence::assessments(c, id, chrono::Local::now().date_naive())?;
    let mut q=c.prepare("SELECT employee_id,task_id,reason,assigned_at FROM goal_assignments WHERE goal_id=?1 ORDER BY id DESC LIMIT 20").map_err(sql)?;
    let rows=q.query_map([id],|r|Ok(json!({"employeeId":r.get::<_,String>(0)?,"taskId":r.get::<_,Option<String>>(1)?,"reason":r.get::<_,String>(2)?,"at":r.get::<_,String>(3)?}))).map_err(sql)?;
    let assignments = rows.collect::<Result<Vec<_>, _>>().map_err(sql)?;
    Ok(
        json!({"version":policy::revision(c,id)?,"assessments":assessments,"decisions":items,"assignments":assignments}),
    )
}

pub fn answer(c: &Connection, id: &str, key: &str, answer: &str) -> Result<(), String> {
    let tx = c.unchecked_transaction().map_err(sql)?;
    let version = policy::revision(c, id)?;
    if answer.trim().is_empty() {
        return Err("请输入决定".into());
    }
    if c.execute("UPDATE goal_decisions SET answer=?1,answered_at=?2 WHERE id=?3 AND goal_id=?4 AND version=?5 AND answer IS NULL",params![answer,db::now_string(),key,id,version]).map_err(sql)?!=1{
        return Err("该决定已处理或版本已过期".into())
    }
    db::record_goal_event(
        c,
        id,
        "decision_answered",
        None,
        &json!({"title":"用户已回复","decisionId":key,"detail":answer}).to_string(),
    )?;
    tx.commit().map_err(sql)?;
    WAKE.notify_one();
    Ok(())
}
