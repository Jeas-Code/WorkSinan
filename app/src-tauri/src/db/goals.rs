use chrono::Local;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::now_string;
use super::triggers::compute_next_run;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    pub id: String,
    pub title: String,
    pub description: String,
    pub success_criteria: String,
    /// active / paused / completed / archived
    pub status: String,
    pub group_id: String,
    pub owner_employee_id: String,
    pub work_dir: Option<String>,
    /// daily / weekly / interval
    pub schedule_kind: String,
    pub schedule_value: String,
    /// 单轮自主 @ 接力的最大跳数（防死循环护栏）
    pub max_hops: i64,
    /// 每日最大自主协作发言/接力次数（防烧额度护栏）
    pub daily_turn_budget: i64,
    pub turns_used_today: i64,
    pub turns_date: String,
    /// 活状态文档（记录当前阶段、阻塞点、未决问题与下一步，AI 每次心跳可自动更新）
    pub current_state: String,
    pub last_heartbeat_at: Option<String>,
    pub next_heartbeat_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalInput {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub success_criteria: String,
    #[serde(default)]
    pub status: Option<String>,
    pub group_id: String,
    pub owner_employee_id: String,
    #[serde(default)]
    pub work_dir: Option<String>,
    #[serde(default)]
    pub schedule_kind: Option<String>,
    #[serde(default)]
    pub schedule_value: Option<String>,
    #[serde(default)]
    pub max_hops: Option<i64>,
    #[serde(default)]
    pub daily_turn_budget: Option<i64>,
    #[serde(default)]
    pub current_state: Option<String>,
}

const GOAL_COLUMNS: &str = "id, title, COALESCE(description,''), COALESCE(success_criteria,''), status, group_id, owner_employee_id, work_dir, schedule_kind, schedule_value, COALESCE(max_hops,3), COALESCE(daily_turn_budget,8), COALESCE(turns_used_today,0), COALESCE(turns_date,''), COALESCE(current_state,''), last_heartbeat_at, next_heartbeat_at, COALESCE(created_at,''), COALESCE(updated_at,'')";

fn goal_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Goal> {
    Ok(Goal {
        id: row.get(0)?,
        title: row.get(1)?,
        description: row.get(2)?,
        success_criteria: row.get(3)?,
        status: row.get(4)?,
        group_id: row.get(5)?,
        owner_employee_id: row.get(6)?,
        work_dir: row.get(7)?,
        schedule_kind: row.get(8)?,
        schedule_value: row.get(9)?,
        max_hops: row.get(10)?,
        daily_turn_budget: row.get(11)?,
        turns_used_today: row.get(12)?,
        turns_date: row.get(13)?,
        current_state: row.get(14)?,
        last_heartbeat_at: row.get(15)?,
        next_heartbeat_at: row.get(16)?,
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
    })
}

fn normalize_status(raw: Option<&str>) -> Result<String, String> {
    let val = raw.unwrap_or("active").trim();
    match val {
        "active" | "paused" | "completed" | "archived" => Ok(val.to_string()),
        other => Err(format!(
            "不支持的目标状态 {other}，可选 active / paused / completed / archived"
        )),
    }
}

pub fn today_date_string() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn list_goals(conn: &Connection, group_id: Option<&str>) -> Result<Vec<Goal>, String> {
    let today = today_date_string();
    let mut goals = match group_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(gid) => {
            let sql = format!(
                "SELECT {GOAL_COLUMNS} FROM goals WHERE group_id = ?1 ORDER BY CASE status WHEN 'active' THEN 0 WHEN 'paused' THEN 1 WHEN 'completed' THEN 2 ELSE 3 END, updated_at DESC"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![gid], goal_from_row)
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        }
        None => {
            let sql = format!(
                "SELECT {GOAL_COLUMNS} FROM goals ORDER BY CASE status WHEN 'active' THEN 0 WHEN 'paused' THEN 1 WHEN 'completed' THEN 2 ELSE 3 END, updated_at DESC"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], goal_from_row)
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        }
    };
    for g in &mut goals {
        if g.turns_date != today {
            g.turns_used_today = 0;
        }
    }
    Ok(goals)
}

pub fn get_goal(conn: &Connection, id: &str) -> Result<Option<Goal>, String> {
    let sql = format!("SELECT {GOAL_COLUMNS} FROM goals WHERE id = ?1");
    let mut goal = conn
        .query_row(&sql, params![id], goal_from_row)
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(ref mut g) = goal {
        if g.turns_date != today_date_string() {
            g.turns_used_today = 0;
        }
    }
    Ok(goal)
}

pub fn insert_goal(conn: &Connection, input: &GoalInput) -> Result<Goal, String> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err("长期目标标题不能为空".to_string());
    }
    let group_id = input.group_id.trim().to_string();
    if group_id.is_empty() {
        return Err("请为长期目标绑定一个聊天群组".to_string());
    }
    let owner_employee_id = input.owner_employee_id.trim().to_string();
    if owner_employee_id.is_empty() {
        return Err("请为长期目标指定一位负责数字员工（Owner）".to_string());
    }
    let status = normalize_status(input.status.as_deref())?;
    let schedule_kind = input
        .schedule_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("daily")
        .to_string();
    let schedule_value = input
        .schedule_value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("09:30")
        .to_string();
    let next_heartbeat_at = if status == "active" {
        Some(compute_next_run(&schedule_kind, &schedule_value)?)
    } else {
        // 依然校验格式，防止暂停态保存非法调度规则
        let _ = compute_next_run(&schedule_kind, &schedule_value)?;
        None
    };

    let now = now_string();
    let goal = Goal {
        id: uuid::Uuid::new_v4().to_string(),
        title,
        description: input.description.trim().to_string(),
        success_criteria: input.success_criteria.trim().to_string(),
        status,
        group_id,
        owner_employee_id,
        work_dir: input
            .work_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        schedule_kind,
        schedule_value,
        max_hops: input.max_hops.unwrap_or(3).clamp(1, 8),
        daily_turn_budget: input.daily_turn_budget.unwrap_or(8).clamp(1, 50),
        turns_used_today: 0,
        turns_date: today_date_string(),
        current_state: input
            .current_state
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string(),
        last_heartbeat_at: None,
        next_heartbeat_at,
        created_at: now.clone(),
        updated_at: now,
    };

    conn.execute(
        "INSERT INTO goals (id, title, description, success_criteria, status, group_id, owner_employee_id, work_dir, schedule_kind, schedule_value, max_hops, daily_turn_budget, turns_used_today, turns_date, current_state, last_heartbeat_at, next_heartbeat_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        params![
            goal.id,
            goal.title,
            goal.description,
            goal.success_criteria,
            goal.status,
            goal.group_id,
            goal.owner_employee_id,
            goal.work_dir,
            goal.schedule_kind,
            goal.schedule_value,
            goal.max_hops,
            goal.daily_turn_budget,
            goal.turns_used_today,
            goal.turns_date,
            goal.current_state,
            goal.last_heartbeat_at,
            goal.next_heartbeat_at,
            goal.created_at,
            goal.updated_at,
        ],
    )
    .map_err(|e| format!("创建长期目标失败: {e}"))?;

    Ok(goal)
}

pub fn update_goal(conn: &Connection, id: &str, input: &GoalInput) -> Result<Goal, String> {
    let existing = get_goal(conn, id)?.ok_or_else(|| format!("长期目标不存在: {id}"))?;
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err("长期目标标题不能为空".to_string());
    }
    let group_id = input.group_id.trim().to_string();
    if group_id.is_empty() {
        return Err("请为长期目标绑定一个聊天群组".to_string());
    }
    let owner_employee_id = input.owner_employee_id.trim().to_string();
    if owner_employee_id.is_empty() {
        return Err("请为长期目标指定一位负责数字员工（Owner）".to_string());
    }
    let status = normalize_status(input.status.as_deref().or(Some(&existing.status)))?;
    let schedule_kind = input
        .schedule_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.schedule_kind)
        .to_string();
    let schedule_value = input
        .schedule_value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.schedule_value)
        .to_string();
    let next_heartbeat_at = if status == "active" {
        Some(compute_next_run(&schedule_kind, &schedule_value)?)
    } else {
        let _ = compute_next_run(&schedule_kind, &schedule_value)?;
        None
    };

    let max_hops = input.max_hops.unwrap_or(existing.max_hops).clamp(1, 8);
    let daily_turn_budget = input
        .daily_turn_budget
        .unwrap_or(existing.daily_turn_budget)
        .clamp(1, 50);
    let current_state = input
        .current_state
        .as_deref()
        .map(str::trim)
        .map(ToString::to_string)
        .unwrap_or(existing.current_state);
    let work_dir = input
        .work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let now = now_string();

    conn.execute(
        "UPDATE goals SET title=?1, description=?2, success_criteria=?3, status=?4, group_id=?5, owner_employee_id=?6, work_dir=?7, schedule_kind=?8, schedule_value=?9, max_hops=?10, daily_turn_budget=?11, current_state=?12, next_heartbeat_at=?13, updated_at=?14 WHERE id=?15",
        params![
            title,
            input.description.trim(),
            input.success_criteria.trim(),
            status,
            group_id,
            owner_employee_id,
            work_dir,
            schedule_kind,
            schedule_value,
            max_hops,
            daily_turn_budget,
            current_state,
            next_heartbeat_at,
            now,
            id,
        ],
    )
    .map_err(|e| format!("更新长期目标失败: {e}"))?;

    get_goal(conn, id)?.ok_or_else(|| "读取更新后的长期目标失败".to_string())
}

pub fn delete_goal(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM goals WHERE id=?1", params![id])
        .map_err(|e| format!("删除长期目标失败: {e}"))?;
    Ok(())
}

/// 查找已启用（active）且到期的长期目标心跳
pub fn list_due_goals(conn: &Connection, now: &str) -> Result<Vec<Goal>, String> {
    let sql = format!(
        "SELECT {GOAL_COLUMNS} FROM goals WHERE status = 'active' AND next_heartbeat_at IS NOT NULL AND next_heartbeat_at <= ?1 ORDER BY next_heartbeat_at ASC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![now], goal_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn mark_goal_heartbeat(
    conn: &Connection,
    id: &str,
    last_heartbeat_at: &str,
    next_heartbeat_at: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE goals SET last_heartbeat_at=?1, next_heartbeat_at=?2, updated_at=?1 WHERE id=?3",
        params![last_heartbeat_at, next_heartbeat_at, id],
    )
    .map_err(|e| format!("更新长期目标心跳时间失败: {e}"))?;
    Ok(())
}

pub fn update_goal_state(conn: &Connection, id: &str, current_state: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE goals SET current_state=?1, updated_at=?2 WHERE id=?3",
        params![current_state.trim(), now_string(), id],
    )
    .map_err(|e| format!("更新长期目标活状态失败: {e}"))?;
    Ok(())
}

/// 消耗 1 次当日自主协作预算；若今日预算已满则返回 `Ok(false)`。
pub fn consume_goal_turn_budget(conn: &Connection, id: &str, today: &str) -> Result<bool, String> {
    let row: Option<(i64, i64, String)> = conn
        .query_row(
            "SELECT daily_turn_budget, turns_used_today, COALESCE(turns_date,'') FROM goals WHERE id=?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((budget, used, date)) = row else {
        return Ok(false);
    };
    let effective_used = if date == today { used } else { 0 };
    if effective_used >= budget.max(1) {
        return Ok(false);
    }
    conn.execute(
        "UPDATE goals SET turns_used_today=?1, turns_date=?2, updated_at=?3 WHERE id=?4",
        params![effective_used + 1, today, now_string(), id],
    )
    .map_err(|e| format!("更新目标每日协作预算失败: {e}"))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn goal_crud_due_detection_and_daily_budget_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("goals.db")).unwrap();

        let created = insert_goal(
            &conn,
            &GoalInput {
                title: "冲刺 v0.4 自主协作版本".to_string(),
                description: "补齐长期目标心跳与 AI 自主 @ 接力".to_string(),
                success_criteria: "cargo test 与 npm test 全绿".to_string(),
                status: Some("active".to_string()),
                group_id: "grp-1".to_string(),
                owner_employee_id: "emp-jase".to_string(),
                work_dir: Some("/tmp/proj".to_string()),
                schedule_kind: Some("daily".to_string()),
                schedule_value: Some("09:30".to_string()),
                max_hops: Some(3),
                daily_turn_budget: Some(2),
                current_state: Some("阶段一：准备建表".to_string()),
            },
        )
        .expect("创建长期目标应成功");

        assert_eq!(created.status, "active");
        assert_eq!(created.max_hops, 3);
        assert_eq!(created.daily_turn_budget, 2);
        assert!(created.next_heartbeat_at.is_some());

        // 强制把 next_heartbeat_at 拨到过去，验证到期检出
        mark_goal_heartbeat(
            &conn,
            &created.id,
            "2026-12-23 09:30:00",
            "2026-12-24 09:30:00",
        )
        .unwrap();
        let due = list_due_goals(&conn, "2026-12-24 10:00:00").unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].id, created.id);

        // 验证每日预算消耗与跨天重置
        assert!(consume_goal_turn_budget(&conn, &created.id, "2026-12-24").unwrap());
        assert!(consume_goal_turn_budget(&conn, &created.id, "2026-12-24").unwrap());
        assert!(
            !consume_goal_turn_budget(&conn, &created.id, "2026-12-24").unwrap(),
            "第 3 次应触发每日预算上限"
        );
        assert!(
            consume_goal_turn_budget(&conn, &created.id, "2026-12-25").unwrap(),
            "跨天后预算应自动重置"
        );

        // 验证活状态更新
        update_goal_state(&conn, &created.id, "阶段二：已完成建表，等待联调").unwrap();
        let loaded = get_goal(&conn, &created.id).unwrap().unwrap();
        assert_eq!(loaded.current_state, "阶段二：已完成建表，等待联调");

        delete_goal(&conn, &created.id).unwrap();
        assert!(get_goal(&conn, &created.id).unwrap().is_none());
    }
}
