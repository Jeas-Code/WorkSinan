use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::chat_orchestrator;
use crate::db::{self, ChatMessage, Goal, GoalInput};
use crate::AppState;

#[tauri::command]
pub fn list_goals(
    state: State<'_, AppState>,
    group_id: Option<String>,
) -> Result<Vec<Goal>, String> {
    let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
    db::list_goals(&conn, group_id.as_deref())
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
