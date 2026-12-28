use super::*;
use serde_json::Value;
use std::collections::HashSet;

/// Candidate scores only break ties inside the approved team. No silent permission upgrades.
fn choose(
    c: &Connection,
    g: &Goal,
    text: &str,
    exclude: &[String],
) -> Result<Option<db::DigitalEmployee>, String> {
    let mut members = policy::members(c, g)?;
    let version = policy::revision(c, &g.id)?;
    if version > 0 {
        let raw: String = c
            .query_row(
                "SELECT snapshot FROM goal_policies WHERE goal_id=?1 AND version=?2",
                params![g.id, version],
                |r| r.get(0),
            )
            .map_err(sql)?;
        let snap: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        members.retain(|id| {
            snap["members"]
                .as_array()
                .is_some_and(|m| m.iter().any(|e| e.as_str() == Some(id)))
        });
    }
    let mut ranked = Vec::new();
    let text = text.to_lowercase();
    let chars: Vec<char> = text.chars().collect();
    let pairs: HashSet<String> = chars.windows(2).map(|x| x.iter().collect()).collect();
    for e in db::list_employees(c, true)? {
        if !members.contains(&e.id) || exclude.contains(&e.id) || !recommend::eligible(&e) {
            continue;
        }
        let skills = e
            .skills
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let profile = format!(
            "{} {} {} {}",
            e.role, e.profile.tags, e.profile.deliverables, skills
        )
        .to_lowercase();
        let matches = pairs
            .iter()
            .filter(|s| profile.contains(s.as_str()))
            .count();
        let (busy,done):(i64,i64)=c.query_row("SELECT count(*) FILTER(WHERE status IN ('todo','running')),count(*) FILTER(WHERE status='done') FROM tasks WHERE employee_id=?1",[&e.id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(sql)?;
        ranked.push((
            (matches, -busy, done.min(10), e.id == g.owner_employee_id),
            e,
        ));
    }
    Ok(ranked.into_iter().max_by_key(|r| r.0).map(|r| r.1))
}
pub fn snapshot(c: &Connection, gid: &str, reason: &str) -> Result<(), String> {
    let ms = db::list_goal_milestones(c, gid)?;
    c.execute("INSERT INTO goal_plans SELECT ?1,COALESCE(MAX(version),0)+1,?2,?3,?4 FROM goal_plans WHERE goal_id=?1",
        params![gid,reason,json!(ms).to_string(),db::now_string()]).map_err(sql)?;
    Ok(())
}
/// A budget change can send a partially completed plan back through approval.
pub fn resume_approved(c: &Connection, id: &str, stages: &[GoalMilestone]) -> Result<(), String> {
    if stages.iter().all(|m| m.status == "completed") {
        return db::update_goal_planning_phase(c, id, "verifying");
    }
    db::update_goal_planning_phase(c, id, "executing")?;
    if !stages
        .iter()
        .any(|m| matches!(m.status.as_str(), "in_progress" | "verifying" | "blocked"))
    {
        if let Some(next) = stages.iter().find(|m| m.status == "pending") {
            db::update_goal_milestone_status(c, &next.id, "in_progress", None)?;
        }
    }
    Ok(())
}

pub fn staff(
    c: &Connection,
    g: &Goal,
    inputs: &mut [db::GoalMilestoneInput],
) -> Result<(), String> {
    let members = policy::members(c, g)?;
    for m in inputs {
        // Omitted fields keep the approved assignment on a status-only edit.
        // An empty selection explicitly requests automatic matching or clearing.
        let clear_reviewer = m.reviewer_employee_id.as_deref() == Some("");
        if g.total_token_budget.is_some() {
            if let Some(id) = &m.id {
                if let Some(prev) = db::get_goal_milestone(c, id)? {
                    if prev.goal_id != g.id {
                        return Err("里程碑归属错误".into());
                    }
                    m.owner_employee_id = m.owner_employee_id.take().or(prev.owner_employee_id);
                    m.reviewer_employee_id =
                        m.reviewer_employee_id.take().or(prev.reviewer_employee_id);
                    m.require_review.get_or_insert(prev.require_review);
                }
            }
            m.owner_employee_id = m
                .owner_employee_id
                .take()
                .filter(|id| !id.trim().is_empty());
            m.reviewer_employee_id = m
                .reviewer_employee_id
                .take()
                .filter(|id| !id.trim().is_empty());
        }
        if m.owner_employee_id
            .as_ref()
            .is_some_and(|id| !members.contains(id))
        {
            return Err("阶段负责人不属于可用团队".into());
        }
        if m.require_review.is_none() {
            m.require_review = Some(true)
        }
        let auto_review = g.total_token_budget.is_some()
            && m.require_review == Some(true)
            && m.reviewer_employee_id.is_none();
        let reviewers: Vec<_> = if auto_review {
            db::list_employees(c, true)?
                .into_iter()
                .filter(|e| members.contains(&e.id) && recommend::reviewer(e))
                .map(|e| e.id)
                .collect()
        } else {
            Vec::new()
        };
        if m.owner_employee_id.is_none() {
            let mut exclude: Vec<_> = m.reviewer_employee_id.iter().cloned().collect();
            if reviewers.len() == 1 {
                exclude.push(reviewers[0].clone());
            }
            m.owner_employee_id = choose(
                c,
                g,
                &format!("{} {} {}", m.title, m.description, m.acceptance_criteria),
                &exclude,
            )?
            .map(|e| e.id);
            if m.owner_employee_id.is_none() && reviewers.len() == 1 {
                m.owner_employee_id = choose(c, g, &m.title, &[])?.map(|e| e.id);
            }
            if g.total_token_budget.is_some() && m.owner_employee_id.is_none() {
                return Err("没有可用的阶段负责人".into());
            }
        }
        if auto_review {
            m.reviewer_employee_id = reviewers
                .into_iter()
                .find(|id| Some(id) != m.owner_employee_id.as_ref());
        }
        if m.reviewer_employee_id.is_some()
            && (m.owner_employee_id == m.reviewer_employee_id
                || !members.contains(m.reviewer_employee_id.as_ref().unwrap()))
        {
            return Err("独立复核岗位与负责人冲突或不在组内".into());
        }
        if clear_reviewer && m.reviewer_employee_id.is_none() {
            // db::upsert_goal_milestones distinguishes clearing from omission.
            m.reviewer_employee_id = Some(String::new());
        }
    }
    Ok(())
}
fn assign(t: &mut Task, e: &db::DigitalEmployee) {
    t.employee_id = Some(e.id.clone());
    t.assigned_tool = if e.runtime_mode == "cloud_llm" {
        Some(crate::config::CLOUD_LLM_TOOL_KEY.into())
    } else {
        e.tool_key.clone()
    };
}
fn history(c: &Connection, t: &Task, reason: &str) -> Result<(), String> {
    c.execute("INSERT INTO goal_assignments(goal_id,milestone_id,task_id,employee_id,reason,assigned_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![t.goal_id,t.milestone_id,t.id,t.employee_id,reason,db::now_string()]).map_err(sql)?;
    Ok(())
}
/// Reconcile approved stages. Retry only unclaimed work and never silently replay ambiguous side effects.
pub fn reconcile(c: &Connection, g: &Goal) -> Result<usize, String> {
    if g.status != "active" || g.planning_phase != "executing" || policy::revision(c, &g.id)? == 0 {
        return Ok(0);
    }
    let tx = c.unchecked_transaction().map_err(sql)?;
    let fresh = policy::active(&tx, &g.id)?;
    if fresh.planning_phase != "executing" {
        return Ok(0);
    }
    let g = &fresh;
    let mut count = 0;
    let stages = db::list_goal_milestones(c, &g.id)?;
    let tasks = db::all_goal_tasks(c, &g.id)?;
    let members = policy::members(c, g)?;
    for m in stages.iter().filter(|m| m.status == "in_progress") {
        let bound: Vec<_> = tasks
            .iter()
            .filter(|t| {
                t.milestone_id.as_ref() == Some(&m.id)
                    && !t.tags.iter().any(|s| s == "milestone-review")
            })
            .collect();
        let exclude: Vec<_> = m.reviewer_employee_id.clone().into_iter().collect();
        let title = format!("{} {}", m.title, m.description);
        if !bound.is_empty() {
            for t in bound {
                if t.status != "todo"
                    || !t.auto_run
                    || t.employee_id
                        .as_ref()
                        .is_some_and(|id| members.contains(id))
                {
                    continue;
                }
                if let Some(e) = choose(c, g, &t.title, &exclude)? {
                    let mut replacement = t.clone();
                    assign(&mut replacement, &e);
                    c.execute("UPDATE tasks SET employee_id=?1,assigned_tool=?2,updated_at=?3 WHERE id=?4 AND status='todo'",params![e.id,replacement.assigned_tool,db::now_string(),t.id]).map_err(sql)?;
                    history(c, &replacement, "原执行人不可用，授权内改派")?;
                    count += 1;
                } else {
                    policy::decision(c, &g.id, &format!("{} 缺少可用执行岗位", m.title))?;
                }
            }
            continue;
        }
        let specified = m
            .owner_employee_id
            .as_ref()
            .filter(|id| members.contains(id) && !exclude.contains(id));
        let selected = match specified {
            Some(id) => db::get_employee(c, id)?,
            None => choose(c, g, &title, &exclude)?,
        };
        let Some(emp) = selected.filter(|e| e.enabled && e.permission_level != "readonly") else {
            policy::decision(c, &g.id, &format!("{} 缺少可用执行岗位", m.title))?;
            continue;
        };
        let rules = super::evidence::rules(c, &g.id)?;
        if rules
            .iter()
            .any(|(_, s)| s.milestone_id == m.id && s.kind == "operation")
        {
            continue;
        }
        let mut t=Task::new(m.title.clone(),format!("目标：{}\n{}\n本阶段：{}\n验收：{}\n交付实际成果及 RESULT.md，列明来源、未决项和交接说明。",g.title,g.description,m.description,m.acceptance_criteria),None,true,vec![]);
        for (oid, s) in rules.iter().filter(|(_, s)| s.milestone_id == m.id) {
            t.description.push_str(&format!(
                "\n验收项 {oid}：{}，交付 {}。调用 {}，注明来源、task_id 和唯一请求编号。",
                s.title,
                s.filename,
                if s.kind == "metric" {
                    "record_metric_observation"
                } else {
                    "submit_goal_evidence"
                }
            ));
        }
        t.goal_id = Some(g.id.clone());
        t.milestone_id = Some(m.id.clone());
        t.source_group_id = Some(g.group_id.clone());
        t.work_dir = g.work_dir.clone();
        t.auto_approve =
            m.require_review || m.reviewer_employee_id.is_some() || m.verify_cmd.is_some();
        t.tags = vec!["goal-stage".into()];
        assign(&mut t, &emp);
        t.depends_on = tasks
            .iter()
            .filter(|t| {
                t.status == "done"
                    && stages.iter().any(|prev| {
                        prev.status == "completed"
                            && prev.seq < m.seq
                            && t.milestone_id.as_ref() == Some(&prev.id)
                    })
                    && !t.tags.iter().any(|s| s == "milestone-review")
            })
            .map(|t| t.id.clone())
            .collect();
        db::insert_task(c, &t)?;
        history(
            c,
            &t,
            if specified.is_some() {
                "按获批阶段负责人派工"
            } else {
                "按技能、在途负荷和经验选人"
            },
        )?;
        c.execute(
            "INSERT INTO goal_handoffs(task_id,inputs,assigned_at) VALUES(?1,?2,?3)",
            params![t.id, json!(t.depends_on).to_string(), db::now_string()],
        )
        .map_err(sql)?;
        count += 1;
    }
    tx.commit().map_err(sql)?;
    Ok(count)
}

/// Reorder unstarted work or substitute an approved owner without rewriting the
/// deliverables, review requirement or command. Deliberately no free-form SQL fields.
pub fn adjust_pending(
    c: &Connection,
    g: &Goal,
    items: &[db::GoalMilestoneInput],
    reason: &str,
) -> Result<Vec<GoalMilestone>, String> {
    if g.planning_phase != "executing" || reason.trim().is_empty() || items.is_empty() {
        return Err("调整前需提供执行中计划和变更依据".into());
    }
    let snapshot: String = c
        .query_row(
            "SELECT snapshot FROM goal_policies WHERE goal_id=?1 ORDER BY version DESC LIMIT 1",
            [&g.id],
            |r| r.get(0),
        )
        .map_err(sql)?;
    let scope: Value = serde_json::from_str(&snapshot).map_err(|e| e.to_string())?;
    let approved = scope["members"].as_array().ok_or("未找到授权岗位")?;
    let members = policy::members(c, g)?;
    let before = db::list_goal_milestones(c, &g.id)?;
    let fixed_seq = before
        .iter()
        .filter(|m| m.status != "pending")
        .map(|m| m.seq)
        .max()
        .unwrap_or(0);
    let mut touched = HashSet::new();
    for item in items {
        let m = before
            .iter()
            .find(|m| Some(&m.id) == item.id.as_ref())
            .ok_or("授权内调整只能引用原阶段")?;
        if !touched.insert(&m.id)
            || m.status != "pending"
            || m.title != item.title
            || !item.description.is_empty()
            || !item.acceptance_criteria.is_empty()
            || item.verify_cmd.is_some()
            || item.status.is_some()
            || item.require_review.is_some()
            || item.reviewer_employee_id.is_some()
            || item.baseline_artifacts.is_some()
            || item.blocked_reason.is_some()
        {
            return Err("只允许调整未开始阶段的序号和负责人，其他变更需要重新审批".into());
        }
        let owner = item
            .owner_employee_id
            .as_ref()
            .or(m.owner_employee_id.as_ref())
            .ok_or("请选择负责人")?;
        if !members.contains(owner)
            || !approved.iter().any(|x| x.as_str() == Some(owner))
            || m.reviewer_employee_id.as_ref() == Some(owner)
            || !db::get_employee(c, owner)?.is_some_and(|e| {
                e.permission_level != "readonly" && e.profile.pending != Some(true)
            })
        {
            return Err("候选未获授权、岗位未就绪或与审核人冲突".into());
        }
        let seq = item.seq.unwrap_or(m.seq);
        if seq <= fixed_seq
            || c.query_row(
                "SELECT EXISTS(SELECT 1 FROM tasks WHERE milestone_id=?1)",
                [&m.id],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sql)?
        {
            return Err("阶段已有任务或顺序越过已开始阶段".into());
        }
        c.execute(
            "UPDATE goal_milestones SET seq=?1,owner_employee_id=?2,updated_at=?3 WHERE id=?4",
            params![seq, owner, db::now_string(), m.id],
        )
        .map_err(sql)?;
    }
    let updated = db::list_goal_milestones(c, &g.id)?;
    if updated.windows(2).any(|pair| pair[0].seq == pair[1].seq) {
        return Err("阶段编号重复，请同时提交相互调换的阶段".into());
    }
    snapshot_change(c, g, &updated, reason)?;
    Ok(updated)
}
fn snapshot_change(
    c: &Connection,
    g: &Goal,
    ms: &[GoalMilestone],
    reason: &str,
) -> Result<(), String> {
    snapshot(c, &g.id, reason)?;
    db::record_goal_event(
        c,
        &g.id,
        "plan_adjusted",
        None,
        &json!({"title":"授权内调整后续阶段","detail":reason,"count":ms.len()}).to_string(),
    )?;
    Ok(())
}
