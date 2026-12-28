use std::path::Path;

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::chat_orchestrator;
use crate::db::{
    self, CanonicalFact, ChatMessage, ConflictTicket, Goal, GoalEvent, GoalInput, GoalMilestone,
    GoalMilestoneInput, MilestoneBaselineArtifact, Task,
};
use crate::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalBoardDetailDto {
    pub oversight: serde_json::Value,
    pub draft_version: String,
    pub goal: Goal,
    pub milestones: Vec<GoalMilestone>,
    pub tasks: Vec<Task>,
    pub recent_events: Vec<GoalEvent>,
    pub canonical_facts: Vec<CanonicalFact>,
    pub open_conflicts: Vec<ConflictTicket>,
    pub final_report_content: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalFinalReportDto {
    pub goal_id: String,
    pub report_path: String,
    pub markdown: String,
    pub milestone_count: usize,
    pub completed_milestones: usize,
    pub task_count: usize,
    pub done_tasks: usize,
    pub fact_count: usize,
    pub open_conflict_count: usize,
}

#[tauri::command]
pub fn list_goals(
    state: State<'_, AppState>,
    group_id: Option<String>,
) -> Result<Vec<Goal>, String> {
    let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
    db::list_goals(&conn, group_id.as_deref())
}

#[tauri::command]
pub fn get_goal_board_detail(
    state: State<'_, AppState>,
    id: String,
) -> Result<GoalBoardDetailDto, String> {
    let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
    let goal = db::get_goal(&conn, &id)?.ok_or_else(|| format!("未找到长期目标: {id}"))?;
    let milestones = db::list_goal_milestones(&conn, &goal.id)?;
    let tasks = db::list_tasks_by_goal(&conn, &goal.id, 100)?;
    let recent_events = db::list_recent_goal_events(&conn, &goal.id, 20)?;
    let canonical_facts = db::list_canonical_facts_for_goal(
        &conn,
        Some(&goal.id),
        goal.work_dir.as_deref(),
        None,
        Some("active"),
        50,
    )
    .unwrap_or_default();
    let open_conflicts =
        db::list_conflict_tickets_for_goal(&conn, Some(&goal.id), Some("open"), 20)
            .unwrap_or_default();
    let final_report_content = goal
        .final_report_path
        .as_deref()
        .and_then(|p| std::fs::read_to_string(p).ok());
    Ok(GoalBoardDetailDto {
        oversight: crate::goal_engine::board(&conn, &id)?,
        draft_version: crate::goal_engine::policy::draft_version(&conn, &goal)?,
        goal,
        milestones,
        tasks,
        recent_events,
        canonical_facts,
        open_conflicts,
        final_report_content,
    })
}

#[tauri::command]
pub fn suggest_goal_plan(
    state: State<'_, AppState>,
    input: GoalInput,
) -> Result<crate::goal_engine::recommend::Suggestion, String> {
    let conn = state.db.lock().map_err(|_| "数据库锁不可用")?;
    crate::goal_engine::recommend::suggest(&conn, &input)
}

#[tauri::command]
pub fn create_goal(
    app: AppHandle,
    state: State<'_, AppState>,
    input: GoalInput,
    stages: Vec<GoalMilestoneInput>,
) -> Result<Goal, String> {
    let goal = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        crate::goal_engine::recommend::create(&conn, input, stages)?
    };
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "created", "goalId": goal.id }),
    );
    Ok(goal)
}

#[tauri::command]
pub fn update_goal(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    input: GoalInput,
) -> Result<Goal, String> {
    let goal = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        let current = db::get_goal(&conn, &id)?.ok_or("目标不存在")?;
        if input.planning_phase.as_deref().is_some_and(|phase| {
            phase != current.planning_phase && !matches!(phase, "planning" | "awaiting_approval")
        }) {
            return Err("请通过计划审批或终验切换阶段".into());
        }
        let mut input = input;
        if matches!(current.planning_phase.as_str(), "executing" | "verifying")
            && (input.title != current.title
                || input.owner_employee_id != current.owner_employee_id
                || input.group_id != current.group_id
                || input.work_dir != current.work_dir
                || input.description != current.description
                || input.success_criteria != current.success_criteria
                || input
                    .total_token_budget
                    .is_some_and(|v| Some(v) != current.total_token_budget)
                || input
                    .daily_token_budget
                    .is_some_and(|v| v != current.daily_token_budget)
                || input
                    .daily_turn_budget
                    .is_some_and(|v| v != current.daily_turn_budget))
        {
            input.planning_phase = Some("awaiting_approval".into());
        }
        db::update_goal(&conn, &id, &input)?
    };
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "updated", "goalId": goal.id }),
    );
    Ok(goal)
}

#[tauri::command]
pub fn update_goal_state(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    current_state: String,
) -> Result<Goal, String> {
    let goal = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        db::update_goal_state(&conn, &id, &current_state)?;
        db::get_goal(&conn, &id)?.ok_or_else(|| format!("未找到长期目标: {id}"))?
    };
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "state-updated", "goalId": goal.id }),
    );
    Ok(goal)
}

#[tauri::command]
pub fn update_goal_planning_phase(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    planning_phase: String,
) -> Result<Goal, String> {
    let goal = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        if !matches!(planning_phase.as_str(), "planning" | "awaiting_approval") {
            return Err("请通过计划审批或验收操作切换阶段".into());
        }
        db::update_goal_planning_phase(&conn, &id, &planning_phase)?;
        db::get_goal(&conn, &id)?.ok_or_else(|| format!("未找到长期目标: {id}"))?
    };
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "phase-updated", "goalId": goal.id }),
    );
    Ok(goal)
}

#[tauri::command]
pub fn upsert_goal_milestones(
    app: AppHandle,
    state: State<'_, AppState>,
    goal_id: String,
    milestones: Vec<GoalMilestoneInput>,
    planning_phase: Option<String>,
) -> Result<Vec<GoalMilestone>, String> {
    let updated = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        if planning_phase
            .as_deref()
            .is_some_and(|p| !matches!(p, "planning" | "awaiting_approval"))
        {
            return Err("不能用编辑里程碑替代计划审批".into());
        }
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let current = db::get_goal(&conn, &goal_id)?.ok_or("目标不存在")?;
        if current.status == "completed" {
            return Err("已完成的目标不可修改".into());
        }
        let mut milestones = milestones;
        if current.total_token_budget.is_some() {
            crate::goal_engine::planner::staff(&conn, &current, &mut milestones)?;
        }
        let list = db::upsert_goal_milestones(&conn, &goal_id, &milestones)?;
        crate::goal_engine::planner::snapshot(&conn, &goal_id, "用户调整里程碑")?;
        if matches!(current.planning_phase.as_str(), "executing" | "verifying") {
            db::update_goal_planning_phase(&conn, &goal_id, "awaiting_approval")?;
        }
        if let Some(ref phase) = planning_phase {
            if !phase.trim().is_empty() {
                db::update_goal_planning_phase(&conn, &goal_id, phase)?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        list
    };
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "milestones-updated", "goalId": goal_id }),
    );
    Ok(updated)
}

#[tauri::command]
pub fn delete_goal_milestone(
    app: AppHandle,
    state: State<'_, AppState>,
    goal_id: String,
    milestone_id: String,
) -> Result<bool, String> {
    {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        if !db::get_goal_milestone(&conn, &milestone_id)?.is_some_and(|m| m.goal_id == goal_id) {
            return Err("里程碑归属错误".into());
        }
        if !db::get_goal(&conn, &goal_id)?
            .is_some_and(|g| matches!(g.planning_phase.as_str(), "planning" | "awaiting_approval"))
        {
            return Err("请先退回计划再移除阶段".into());
        }
        if crate::goal_engine::evidence::rules(&conn, &goal_id)?
            .iter()
            .any(|(_, r)| r.milestone_id == milestone_id)
        {
            return Err("里程碑已有关联验收项".into());
        }
        db::delete_goal_milestone(&conn, &milestone_id)?;
    }
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "milestone-deleted", "goalId": goal_id }),
    );
    Ok(true)
}

/// 审批通过长期目标的执行计划：切入 executing 阶段、激活首个待执行里程碑、记录审计事件，并可选立即发起站会
#[tauri::command]
pub fn approve_goal_plan(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    start_now: Option<bool>,
    draft_version: String,
) -> Result<Goal, String> {
    let (goal, notice_msg) = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        let existing = db::get_goal(&conn, &id)?.ok_or_else(|| format!("未找到长期目标: {id}"))?;
        let approval = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        if crate::goal_engine::policy::draft_version(&approval, &existing)? != draft_version {
            return Err("审批期间计划或授权范围已变化，请重新核对".into());
        }
        crate::goal_engine::policy::approve(&approval, &existing)?;
        let milestones = db::list_goal_milestones(&conn, &id)?;
        crate::goal_engine::planner::resume_approved(&approval, &id, &milestones)?;

        let event = db::record_goal_event(
            &conn,
            &id,
            "plan_approved",
            None,
            &json!({ "title": existing.title, "milestoneCount": milestones.len() }).to_string(),
        )?;

        // A structured plan already contains the first assignment. Keep its audit
        // event, but don't buy another model turn to read the same plan back.
        if existing.total_token_budget.is_some() {
            db::mark_goal_events_handled(&conn, &[event.id])?;
        }
        let updated = db::get_goal(&conn, &id)?.ok_or_else(|| format!("未找到长期目标: {id}"))?;
        let now = db::now_string();
        let notice = ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            group_id: existing.group_id.clone(),
            sender_type: "system".to_string(),
            sender_id: "goal_plan_approved".to_string(),
            content: format!(
                "✅ **已批准长期目标执行计划：{title}**（共 {count} 个里程碑，已切入 `{phase}` 阶段）",
                phase = updated.planning_phase,
                title = existing.title,
                count = milestones.len()
            ),
            mentions: Vec::new(),
            reply_to_id: None,
            linked_task_ids: Vec::new(),
            tool_calls_log: Vec::new(),
            attachments: Vec::new(),
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        let saved_notice = if db::insert_chat_message(&conn, &notice).is_ok() {
            Some(notice)
        } else {
            None
        };
        crate::goal_engine::planner::snapshot(&conn, &id, "用户批准执行计划")?;
        approval.commit().map_err(|e| e.to_string())?;
        (updated, saved_notice)
    };

    if let Some(ref msg) = notice_msg {
        let _ = app.emit("chat-message-created", msg);
    }
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "plan-approved", "goalId": goal.id }),
    );

    if start_now.unwrap_or(true) && goal.status == "active" && goal.planning_phase == "executing" {
        crate::goal_engine::WAKE.notify_one();
        if goal.total_token_budget.is_none() {
            let _ = chat_orchestrator::trigger_goal_heartbeat(
                &app,
                &state.db,
                &state.config,
                &state.running,
                &goal.id,
                true,
            );
        }
    }

    Ok(goal)
}

/// 退回长期目标计划并附带修改意见：切回 planning 阶段、记录事件，并在群聊中唤醒牵头人重新规划
#[tauri::command]
pub fn request_goal_plan_revision(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    feedback: String,
) -> Result<Goal, String> {
    let trimmed = feedback.trim().to_string();
    let goal = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        let existing = db::get_goal(&conn, &id)?.ok_or_else(|| format!("未找到长期目标: {id}"))?;
        db::update_goal_planning_phase(&conn, &id, "planning")?;
        let _ = db::record_goal_event(
            &conn,
            &id,
            "plan_revision_requested",
            None,
            &json!({ "title": existing.title, "feedback": trimmed }).to_string(),
        );
        db::get_goal(&conn, &id)?.ok_or_else(|| format!("未找到长期目标: {id}"))?
    };

    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "plan-revision-requested", "goalId": goal.id }),
    );

    if goal.status == "active" {
        let _ = chat_orchestrator::trigger_goal_plan_revision(
            &app,
            &state.db,
            &state.config,
            &state.running,
            &goal.id,
            &trimmed,
        );
    }

    Ok(goal)
}

#[tauri::command]
pub fn delete_goal(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<bool, String> {
    {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        db::delete_goal(&conn, &id)?;
    }
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "deleted", "goalId": id }),
    );
    Ok(true)
}

#[tauri::command]
pub fn run_goal_heartbeat_now(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<ChatMessage, String> {
    chat_orchestrator::trigger_goal_heartbeat(
        &app,
        &state.db,
        &state.config,
        &state.running,
        &id,
        true,
    )
}

/// 自动收集某里程碑下已完成普通任务的 RESULT.md 作为默认冻结基线产物
pub fn collect_default_milestone_baselines(
    conn: &rusqlite::Connection,
    workspace_root: &Path,
    goal_id: &str,
    milestone_id: &str,
    review_task_id: Option<&str>,
) -> Vec<MilestoneBaselineArtifact> {
    let tasks = db::all_goal_tasks(conn, goal_id).unwrap_or_default();
    let mut out = Vec::new();
    for t in tasks {
        if t.milestone_id.as_deref() != Some(milestone_id) || t.status != "done" {
            continue;
        }
        if t.tags.iter().any(|s| s == "milestone-review")
            || review_task_id.is_some_and(|rid| rid == t.id)
        {
            continue;
        }
        let result_path = t
            .output_dir
            .as_deref()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| workspace_root.join("outputs").join(&t.id))
            .join("RESULT.md");
        if !result_path.is_file() {
            continue;
        }
        let raw = std::fs::read_to_string(&result_path).unwrap_or_default();
        let summary: String = raw
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("---"))
            .take(4)
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(240)
            .collect();
        out.push(MilestoneBaselineArtifact {
            task_id: Some(t.id.clone()),
            title: t.title.clone(),
            path: result_path.to_string_lossy().to_string(),
            summary,
        });
    }
    out
}

/// 确定性汇编长期目标终版交付报告并落盘至 `outputs/goals/<goal_id>/FINAL_REPORT.md`
pub fn compile_goal_final_report_inner(
    conn: &rusqlite::Connection,
    workspace_root: &Path,
    goal_id: &str,
) -> Result<GoalFinalReportDto, String> {
    let goal = db::get_goal(conn, goal_id)?.ok_or_else(|| format!("未找到长期目标: {goal_id}"))?;
    let milestones = db::list_goal_milestones(conn, &goal.id)?;
    let tasks = db::all_goal_tasks(conn, goal_id)?;
    let facts = db::list_canonical_facts_for_goal(
        conn,
        Some(&goal.id),
        goal.work_dir.as_deref(),
        None,
        Some("active"),
        50,
    )
    .unwrap_or_default();
    let open_conflicts = db::list_conflict_tickets_for_goal(conn, Some(&goal.id), Some("open"), 30)
        .unwrap_or_default();

    let completed_milestones = milestones
        .iter()
        .filter(|m| m.status == "completed")
        .count();
    let done_tasks = tasks.iter().filter(|t| t.status == "done").count();
    let now = db::now_string();

    let mut md = String::new();
    md.push_str(&format!("# 长期目标终版交付报告：{}\n\n", goal.title));
    md.push_str(&format!("- 目标 ID：`{}`\n", goal.id));
    md.push_str(&format!(
        "- 当前状态：`{}` | 规划阶段：`{}` | 汇编时间：{}\n",
        goal.status, goal.planning_phase, now
    ));
    md.push_str(&format!(
        "- 里程碑进度：{}/{} | 关联任务完成：{}/{}\n",
        completed_milestones,
        milestones.len(),
        done_tasks,
        tasks.len()
    ));
    md.push_str(&format!("- {}\n", goal.budget_summary()));
    for a in
        crate::goal_engine::evidence::assessments(conn, goal_id, chrono::Local::now().date_naive())?
    {
        md.push_str(&format!(
            "\n- {} · {}，有效证据 {}/{}，补交 {}，观测值 {}\n",
            a["rule"]["title"], a["status"], a["verified"], a["expected"], a["late"], a["actual"]
        ));
    }
    if !goal.description.trim().is_empty() {
        md.push_str(&format!("\n## 目标说明\n\n{}\n", goal.description.trim()));
    }
    if !goal.success_criteria.trim().is_empty() {
        md.push_str(&format!(
            "\n## 总验收标准\n\n{}\n",
            goal.success_criteria.trim()
        ));
    }

    md.push_str("\n## 阶段里程碑与基线交付物\n\n");
    if milestones.is_empty() {
        md.push_str("（未配置阶段里程碑）\n");
    } else {
        for m in &milestones {
            md.push_str(&format!(
                "### M{}. {}（状态：`{}`）\n\n",
                m.seq, m.title, m.status
            ));
            if !m.acceptance_criteria.trim().is_empty() {
                md.push_str(&format!("- 验收标准：{}\n", m.acceptance_criteria.trim()));
            }
            if let Some(ref cmd) = m.verify_cmd {
                if !cmd.trim().is_empty() {
                    md.push_str(&format!("- 自动验收命令：`{}`\n", cmd.trim()));
                }
            }
            if let Some(ref reason) = m.blocked_reason {
                if !reason.trim().is_empty() {
                    md.push_str(&format!("- 阻塞/打回原因：{}\n", reason.trim()));
                }
            }
            if !m.baseline_artifacts.is_empty() {
                md.push_str("- 冻结基线产物：\n");
                for art in &m.baseline_artifacts {
                    let sum = if art.summary.trim().is_empty() {
                        String::new()
                    } else {
                        format!(" — {}", art.summary.trim())
                    };
                    md.push_str(&format!("  - **{}** (`{}`){}\n", art.title, art.path, sum));
                }
            }
            let ms_tasks: Vec<&Task> = tasks
                .iter()
                .filter(|t| t.milestone_id.as_deref() == Some(m.id.as_str()))
                .collect();
            if !ms_tasks.is_empty() {
                md.push_str("- 阶段关联任务：\n");
                for t in ms_tasks {
                    let note = t
                        .review_note
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| format!("（{}）", s.chars().take(120).collect::<String>()))
                        .unwrap_or_default();
                    md.push_str(&format!(
                        "  - [{}] {} (`{}`){}\n",
                        t.status, t.title, t.id, note
                    ));
                }
            }
            md.push('\n');
        }
    }

    md.push_str("## 已核验规范事实（L1）\n\n");
    if facts.is_empty() {
        md.push_str("（暂无绑定到本目标的已核验规范事实）\n");
    } else {
        for f in &facts {
            md.push_str(&format!(
                "- **{}** = `{}` (v{}, 出处: `{}`)\n",
                f.subject_key, f.fact_value, f.version, f.source_rel_path
            ));
        }
    }

    if !open_conflicts.is_empty() {
        md.push_str("\n## 待裁决事实冲突（需人工关注）\n\n");
        for c in &open_conflicts {
            md.push_str(&format!(
                "- [{}] `{}`：现有值 `{}` vs 新候选 `{}`（出处：`{}`）\n",
                c.severity, c.subject_key, c.existing_value, c.candidate_value, c.source_rel_path
            ));
        }
    }

    if !goal.current_state.trim().is_empty() {
        md.push_str(&format!(
            "\n## 最新活状态摘要\n\n{}\n",
            goal.current_state.trim()
        ));
    }

    let out_dir = workspace_root.join("outputs").join("goals").join(&goal.id);
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("创建目标交付目录失败: {e}"))?;
    let report_file = out_dir.join("FINAL_REPORT.md");
    std::fs::write(&report_file, &md).map_err(|e| format!("写入目标终版交付报告失败: {e}"))?;
    let report_path = report_file.to_string_lossy().to_string();
    db::set_goal_final_report_path(conn, &goal.id, Some(&report_path))?;

    Ok(GoalFinalReportDto {
        goal_id: goal.id,
        report_path,
        markdown: md,
        milestone_count: milestones.len(),
        completed_milestones,
        task_count: tasks.len(),
        done_tasks,
        fact_count: facts.len(),
        open_conflict_count: open_conflicts.len(),
    })
}

#[tauri::command]
pub fn update_goal_milestone_baselines(
    app: AppHandle,
    state: State<'_, AppState>,
    goal_id: String,
    milestone_id: String,
    baselines: Vec<MilestoneBaselineArtifact>,
) -> Result<GoalMilestone, String> {
    let updated = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        db::set_goal_milestone_baselines(&conn, &milestone_id, &baselines)?
    };
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "baselines-updated", "goalId": goal_id }),
    );
    Ok(updated)
}

#[tauri::command]
pub fn compile_goal_final_report(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<GoalFinalReportDto, String> {
    let root = state
        .config
        .read()
        .map(|b| b.workspace_root.clone())
        .map_err(|_| "配置锁不可用".to_string())?;
    let dto = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        compile_goal_final_report_inner(&conn, &root, &id)?
    };
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "final-report-compiled", "goalId": id }),
    );
    Ok(dto)
}

/// 人工确认长期目标整体验收完成：汇编最新终版报告、可选沉淀至知识库、并标记目标与阶段均为 completed
#[tauri::command]
pub fn complete_goal_verification(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    save_to_knowledge: Option<bool>,
) -> Result<Goal, String> {
    let root = state
        .config
        .read()
        .map(|b| b.workspace_root.clone())
        .map_err(|_| "配置锁不可用".to_string())?;
    let (goal, notice_msg) = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        crate::goal_engine::check_final(&conn, &id)?;
        let report = compile_goal_final_report_inner(&conn, &root, &id)?;
        let saved_doc_rel = if save_to_knowledge.unwrap_or(false) {
            let kb_dir = root.join("data").join("knowledge");
            let _ = std::fs::create_dir_all(&kb_dir);
            let safe_slug: String = id.chars().take(8).collect();
            let date_tag = db::today_date_string();
            let filename = format!("{date_tag}-goal-report-{safe_slug}.md");
            let rel_path = format!("data/knowledge/{filename}");
            let full_path = root.join(&rel_path);
            let doc_title = format!(
                "{} - 终版交付报告",
                db::get_goal(&conn, &id)?
                    .map(|g| g.title)
                    .unwrap_or_else(|| id.clone())
            );
            let content = format!(
                "---\ntitle: \"{}\"\ntags: [长期目标, 交付报告]\n---\n\n{}",
                doc_title.replace('"', "'"),
                report.markdown
            );
            if std::fs::write(&full_path, &content).is_ok() {
                let _ = db::upsert_document(
                    &conn,
                    "knowledge",
                    &rel_path,
                    &doc_title,
                    r#"["长期目标","交付报告"]"#,
                    &format!(
                        "长期目标终版交付报告（里程碑 {}/{}）",
                        report.completed_milestones, report.milestone_count
                    ),
                    &content,
                    &db::now_string(),
                );
                Some(rel_path)
            } else {
                None
            }
        } else {
            None
        };
        let done_goal = db::complete_goal_verification_db(&conn, &id)?;
        let now = db::now_string();
        let kb_hint = saved_doc_rel
            .as_deref()
            .map(|p| format!("，并已沉淀至知识库 `{p}`"))
            .unwrap_or_default();
        let notice = ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            group_id: done_goal.group_id.clone(),
            sender_type: "system".to_string(),
            sender_id: "goal_completed".to_string(),
            content: format!(
                "🎉 **长期目标整体验收完成：{title}**（终版报告：`{path}`{kb_hint}）",
                title = done_goal.title,
                path = report.report_path,
            ),
            mentions: Vec::new(),
            reply_to_id: None,
            linked_task_ids: Vec::new(),
            tool_calls_log: Vec::new(),
            attachments: Vec::new(),
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        let saved_notice = if db::insert_chat_message(&conn, &notice).is_ok() {
            Some(notice)
        } else {
            None
        };
        (done_goal, saved_notice)
    };

    if let Some(ref msg) = notice_msg {
        let _ = app.emit("chat-message-created", msg);
    }
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "verification-completed", "goalId": goal.id }),
    );
    Ok(goal)
}

#[tauri::command]
pub fn configure_goal_objective(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    rule: crate::goal_engine::evidence::Rule,
) -> Result<String, String> {
    let key = {
        let c = state.db.lock().map_err(|_| "数据库不可用")?;
        crate::goal_engine::evidence::configure(&c, &id, &rule)?
    };
    let _ = app.emit("goals-changed", json!({"goalId":id}));
    Ok(key)
}

#[tauri::command]
pub fn update_goal_objective(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    objective_id: String,
    rule: crate::goal_engine::evidence::Rule,
) -> Result<(), String> {
    {
        let c = state.db.lock().map_err(|_| "数据库不可用")?;
        crate::goal_engine::evidence::update(&c, &id, &objective_id, &rule)?;
    }
    let _ = app.emit("goals-changed", json!({"goalId":id}));
    Ok(())
}

#[tauri::command]
pub fn delete_goal_objective(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    objective_id: String,
) -> Result<(), String> {
    {
        let c = state.db.lock().map_err(|_| "数据库不可用")?;
        crate::goal_engine::evidence::remove(&c, &id, &objective_id)?;
    }
    let _ = app.emit("goals-changed", json!({"goalId":id}));
    Ok(())
}

#[tauri::command]
pub fn resolve_goal_decision(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    decision_id: String,
    answer: String,
) -> Result<(), String> {
    {
        let c = state.db.lock().map_err(|_| "数据库不可用")?;
        crate::goal_engine::answer(&c, &id, &decision_id, &answer)?;
    }
    let _ = app.emit("goals-changed", json!({"goalId":id}));
    Ok(())
}
