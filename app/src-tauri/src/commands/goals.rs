use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::chat_orchestrator;
use crate::db::{
    self, ChatMessage, Goal, GoalEvent, GoalInput, GoalMilestone, GoalMilestoneInput, Task,
};
use crate::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalBoardDetailDto {
    pub goal: Goal,
    pub milestones: Vec<GoalMilestone>,
    pub tasks: Vec<Task>,
    pub recent_events: Vec<GoalEvent>,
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
    Ok(GoalBoardDetailDto {
        goal,
        milestones,
        tasks,
        recent_events,
    })
}

#[tauri::command]
pub fn create_goal(
    app: AppHandle,
    state: State<'_, AppState>,
    input: GoalInput,
) -> Result<Goal, String> {
    let goal = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        db::insert_goal(&conn, &input)?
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
        let list = db::upsert_goal_milestones(&conn, &goal_id, &milestones)?;
        if let Some(ref phase) = planning_phase {
            if !phase.trim().is_empty() {
                db::update_goal_planning_phase(&conn, &goal_id, phase)?;
            }
        }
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
) -> Result<Goal, String> {
    let (goal, notice_msg) = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        let existing = db::get_goal(&conn, &id)?.ok_or_else(|| format!("未找到长期目标: {id}"))?;
        db::update_goal_planning_phase(&conn, &id, "executing")?;

        let milestones = db::list_goal_milestones(&conn, &id)?;
        let has_in_progress = milestones.iter().any(|m| m.status == "in_progress");
        if !has_in_progress {
            if let Some(first_pending) = milestones.iter().find(|m| m.status == "pending") {
                let _ =
                    db::update_goal_milestone_status(&conn, &first_pending.id, "in_progress", None);
            }
        }

        let _ = db::record_goal_event(
            &conn,
            &id,
            "plan_approved",
            None,
            &json!({ "title": existing.title, "milestoneCount": milestones.len() }).to_string(),
        );

        let now = db::now_string();
        let notice = ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            group_id: existing.group_id.clone(),
            sender_type: "system".to_string(),
            sender_id: "goal_plan_approved".to_string(),
            content: format!(
                "✅ **已批准长期目标执行计划：{title}**（共 {count} 个里程碑，已切入 `executing` 阶段）",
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
        let updated = db::get_goal(&conn, &id)?.ok_or_else(|| format!("未找到长期目标: {id}"))?;
        (updated, saved_notice)
    };

    if let Some(ref msg) = notice_msg {
        let _ = app.emit("chat-message-created", msg);
    }
    let _ = app.emit(
        "goals-changed",
        json!({ "reason": "plan-approved", "goalId": goal.id }),
    );

    if start_now.unwrap_or(true) && goal.status == "active" {
        let _ = chat_orchestrator::trigger_goal_heartbeat(
            &app,
            &state.db,
            &state.config,
            &state.running,
            &goal.id,
            true,
        );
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
