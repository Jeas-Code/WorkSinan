use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::db::{self, DigitalEmployee, EmployeeInput};
use crate::AppState;

fn validate_employee_tool(state: &AppState, input: &EmployeeInput) -> Result<(), String> {
    if let Some(key) = input
        .tool_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?;
        if !bundle.tools.tools.contains_key(key) {
            return Err(format!("绑定的工具配置不存在: {key}"));
        }
    }
    Ok(())
}

#[tauri::command]
pub fn list_employees(
    state: State<'_, AppState>,
    enabled_only: Option<bool>,
) -> Result<Vec<DigitalEmployee>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_employees(&conn, enabled_only.unwrap_or(false))
}

#[tauri::command]
pub fn create_employee(
    app: AppHandle,
    state: State<'_, AppState>,
    input: EmployeeInput,
) -> Result<DigitalEmployee, String> {
    validate_employee_tool(&state, &input)?;
    let created = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::insert_employee(&conn, &input)?
    };
    let _ = app.emit(
        "employees-changed",
        json!({ "reason": "created", "employeeId": created.id }),
    );
    Ok(created)
}

#[tauri::command]
pub fn update_employee(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    input: EmployeeInput,
) -> Result<DigitalEmployee, String> {
    validate_employee_tool(&state, &input)?;
    let updated = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::update_employee(&conn, &id, &input)?
    };
    let _ = app.emit(
        "employees-changed",
        json!({ "reason": "updated", "employeeId": updated.id }),
    );
    Ok(updated)
}

#[tauri::command]
pub fn delete_employee(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_employee(&conn, &id)?;
    }
    let _ = app.emit(
        "employees-changed",
        json!({ "reason": "deleted", "employeeId": id }),
    );
    Ok(())
}

#[tauri::command]
pub fn seed_default_employees(
    app: AppHandle,
    state: State<'_, AppState>,
    only_if_empty: Option<bool>,
) -> Result<Vec<DigitalEmployee>, String> {
    let list = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::seed_default_employees(&conn, only_if_empty.unwrap_or(false))?
    };
    let _ = app.emit("employees-changed", json!({ "reason": "seeded" }));
    Ok(list)
}
