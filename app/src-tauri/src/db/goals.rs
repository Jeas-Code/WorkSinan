use chrono::Local;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::now_string;
use super::triggers::compute_next_run;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    #[serde(default)]
    pub project_id: Option<String>,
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
    /// 规划阶段：planning / awaiting_approval / executing / verifying / completed
    #[serde(default = "default_planning_phase")]
    pub planning_phase: String,
    /// 每日 Token 预算上限（0 表示不限制）
    #[serde(default)]
    pub daily_token_budget: i64,
    /// 新目标以全程预算为准，历史目标保留原日限额。
    #[serde(default)]
    pub total_token_budget: Option<i64>,
    #[serde(default)]
    pub total_tokens_used: i64,
    #[serde(default)]
    pub total_turns_used: i64,
    /// 今日已消耗 Token 数
    #[serde(default)]
    pub tokens_used_today: i64,
    /// 最近一次事件驱动唤醒时间
    #[serde(default)]
    pub last_event_wakeup_at: Option<String>,
    /// 执行态无活跃任务停滞检测阈值（分钟，0 表示关闭）
    #[serde(default = "default_stall_timeout_minutes")]
    pub stall_timeout_minutes: i64,
    /// 最近一次停滞告警唤醒时间
    #[serde(default)]
    pub last_stall_alert_at: Option<String>,
    /// 终审阶段汇编生成的终版交付报告路径
    #[serde(default)]
    pub final_report_path: Option<String>,
}

fn default_planning_phase() -> String {
    "executing".to_string()
}

fn default_stall_timeout_minutes() -> i64 {
    30
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneBaselineArtifact {
    #[serde(default)]
    pub task_id: Option<String>,
    pub title: String,
    pub path: String,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalInput {
    #[serde(default)]
    pub project_id: Option<String>,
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
    #[serde(default)]
    pub planning_phase: Option<String>,
    #[serde(default)]
    pub daily_token_budget: Option<i64>,
    #[serde(default)]
    pub total_token_budget: Option<i64>,
    #[serde(default)]
    pub stall_timeout_minutes: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalMilestone {
    pub id: String,
    pub goal_id: String,
    pub seq: i64,
    pub title: String,
    pub description: String,
    pub acceptance_criteria: String,
    pub verify_cmd: Option<String>,
    /// pending / in_progress / verifying / completed / blocked
    pub status: String,
    pub blocked_reason: Option<String>,
    pub completed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// 可选阶段负责人（留空回退目标牵头人）
    #[serde(default)]
    pub owner_employee_id: Option<String>,
    /// 可选指定审查员（留空自动匹配群内具备审查权限的员工）
    #[serde(default)]
    pub reviewer_employee_id: Option<String>,
    /// 是否强制走独立审查员门禁
    #[serde(default)]
    pub require_review: bool,
    /// 当前挂载的里程碑验收任务 ID
    #[serde(default)]
    pub review_task_id: Option<String>,
    /// 已冻结的权威基线交付物列表
    #[serde(default)]
    pub baseline_artifacts: Vec<MilestoneBaselineArtifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalMilestoneInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub seq: Option<i64>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub acceptance_criteria: String,
    #[serde(default)]
    pub verify_cmd: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub blocked_reason: Option<String>,
    #[serde(default)]
    pub owner_employee_id: Option<String>,
    #[serde(default)]
    pub reviewer_employee_id: Option<String>,
    #[serde(default)]
    pub require_review: Option<bool>,
    #[serde(default)]
    pub baseline_artifacts: Option<Vec<MilestoneBaselineArtifact>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalEvent {
    pub id: String,
    pub goal_id: String,
    pub event_type: String,
    pub source_task_id: Option<String>,
    pub payload_json: String,
    pub handled: bool,
    pub created_at: String,
    pub handled_at: Option<String>,
}

const GOAL_COLUMNS: &str = "id, title, COALESCE(description,''), COALESCE(success_criteria,''), status, group_id, owner_employee_id, work_dir, schedule_kind, schedule_value, COALESCE(max_hops,3), COALESCE(daily_turn_budget,8), COALESCE(turns_used_today,0), COALESCE(turns_date,''), COALESCE(current_state,''), last_heartbeat_at, next_heartbeat_at, COALESCE(created_at,''), COALESCE(updated_at,''), COALESCE(planning_phase,'executing'), COALESCE(daily_token_budget,0), COALESCE(tokens_used_today,0), last_event_wakeup_at, COALESCE(stall_timeout_minutes,30), last_stall_alert_at, final_report_path, total_token_budget,
    (SELECT COALESCE(SUM(units),0) FROM goal_budget_entries WHERE goal_id=goals.id AND kind='token'),
    (SELECT COALESCE(SUM(units),0) FROM goal_budget_entries WHERE goal_id=goals.id AND kind='turn'),project_id";

const MILESTONE_COLUMNS: &str = "id, goal_id, seq, title, COALESCE(description,''), COALESCE(acceptance_criteria,''), verify_cmd, status, blocked_reason, completed_at, COALESCE(created_at,''), COALESCE(updated_at,''), owner_employee_id, reviewer_employee_id, COALESCE(require_review,0), review_task_id, COALESCE(baseline_artifacts,'[]')";

const EVENT_COLUMNS: &str =
    "id, goal_id, event_type, source_task_id, COALESCE(payload_json,'{}'), handled, COALESCE(created_at,''), handled_at";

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
        planning_phase: row.get(19)?,
        daily_token_budget: row.get(20)?,
        tokens_used_today: row.get(21)?,
        last_event_wakeup_at: row.get(22)?,
        stall_timeout_minutes: row.get(23)?,
        last_stall_alert_at: row.get(24)?,
        final_report_path: row.get(25)?,
        total_token_budget: row.get(26)?,
        total_tokens_used: row.get(27)?,
        total_turns_used: row.get(28)?,
        project_id: row.get(29)?,
    })
}

fn milestone_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<GoalMilestone> {
    let baseline_raw: String = row.get(16)?;
    let baseline_artifacts: Vec<MilestoneBaselineArtifact> =
        serde_json::from_str(&baseline_raw).unwrap_or_default();
    Ok(GoalMilestone {
        id: row.get(0)?,
        goal_id: row.get(1)?,
        seq: row.get(2)?,
        title: row.get(3)?,
        description: row.get(4)?,
        acceptance_criteria: row.get(5)?,
        verify_cmd: row.get(6)?,
        status: row.get(7)?,
        blocked_reason: row.get(8)?,
        completed_at: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        owner_employee_id: row.get(12)?,
        reviewer_employee_id: row.get(13)?,
        require_review: row.get::<_, i64>(14)? != 0,
        review_task_id: row.get(15)?,
        baseline_artifacts,
    })
}

fn event_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<GoalEvent> {
    Ok(GoalEvent {
        id: row.get(0)?,
        goal_id: row.get(1)?,
        event_type: row.get(2)?,
        source_task_id: row.get(3)?,
        payload_json: row.get(4)?,
        handled: row.get::<_, i64>(5)? != 0,
        created_at: row.get(6)?,
        handled_at: row.get(7)?,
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

fn normalize_planning_phase(raw: Option<&str>) -> Result<String, String> {
    let val = raw.unwrap_or("executing").trim();
    match val {
        "planning" | "awaiting_approval" | "executing" | "verifying" | "completed" => {
            Ok(val.to_string())
        }
        other => Err(format!(
            "不支持的目标规划阶段 {other}，可选 planning / awaiting_approval / executing / verifying / completed"
        )),
    }
}

fn normalize_milestone_status(raw: Option<&str>) -> Result<String, String> {
    let val = raw.unwrap_or("pending").trim();
    match val {
        "pending" | "in_progress" | "verifying" | "completed" | "blocked" => Ok(val.to_string()),
        other => Err(format!(
            "不支持的里程碑状态 {other}，可选 pending / in_progress / verifying / completed / blocked"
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
            g.tokens_used_today = 0;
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
            g.tokens_used_today = 0;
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
    let planning_phase = normalize_planning_phase(input.planning_phase.as_deref())?;
    if status == "completed" || planning_phase == "completed" {
        return Err("新目标不能直接标记为完成".into());
    }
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
    if let Some(id) = &input.project_id {
        crate::projects::active(conn, id)?;
    }
    let goal = Goal {
        project_id: input.project_id.clone(),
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
        daily_turn_budget: if input.total_token_budget.is_some() {
            0
        } else {
            input.daily_turn_budget.unwrap_or(8).clamp(1, 50)
        },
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
        planning_phase,
        daily_token_budget: if input.total_token_budget.is_some() {
            0
        } else {
            input.daily_token_budget.unwrap_or(0).max(0)
        },
        total_token_budget: input.total_token_budget,
        total_tokens_used: 0,
        total_turns_used: 0,
        tokens_used_today: 0,
        last_event_wakeup_at: None,
        stall_timeout_minutes: input.stall_timeout_minutes.unwrap_or(30).clamp(0, 1440),
        last_stall_alert_at: None,
        final_report_path: None,
    };

    conn.execute(
        "INSERT INTO goals (id, title, description, success_criteria, status, group_id, owner_employee_id, work_dir, schedule_kind, schedule_value, max_hops, daily_turn_budget, turns_used_today, turns_date, current_state, last_heartbeat_at, next_heartbeat_at, created_at, updated_at, planning_phase, daily_token_budget, tokens_used_today, last_event_wakeup_at, stall_timeout_minutes, last_stall_alert_at, final_report_path, total_token_budget, project_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)",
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
            goal.planning_phase,
            goal.daily_token_budget,
            goal.tokens_used_today,
            goal.last_event_wakeup_at,
            goal.stall_timeout_minutes,
            goal.last_stall_alert_at,
            goal.final_report_path,
            goal.total_token_budget,
            goal.project_id,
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
    let planning_phase = normalize_planning_phase(
        input
            .planning_phase
            .as_deref()
            .or(Some(&existing.planning_phase)),
    )?;
    if status == "completed" || planning_phase == "completed" {
        return Err("请通过整体验收完成目标".into());
    }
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
    let total_token_budget = input.total_token_budget.or(existing.total_token_budget);
    let (daily_turn_budget, daily_token_budget) = if total_token_budget.is_some() {
        (0, 0)
    } else {
        (
            input
                .daily_turn_budget
                .unwrap_or(existing.daily_turn_budget)
                .clamp(1, 50),
            input
                .daily_token_budget
                .unwrap_or(existing.daily_token_budget)
                .max(0),
        )
    };
    let stall_timeout_minutes = input
        .stall_timeout_minutes
        .unwrap_or(existing.stall_timeout_minutes)
        .clamp(0, 1440);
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
        "UPDATE goals SET title=?1, description=?2, success_criteria=?3, status=?4, group_id=?5, owner_employee_id=?6, work_dir=?7, schedule_kind=?8, schedule_value=?9, max_hops=?10, daily_turn_budget=?11, current_state=?12, next_heartbeat_at=?13, updated_at=?14, planning_phase=?15, daily_token_budget=?16, stall_timeout_minutes=?17, total_token_budget=?18 WHERE id=?19",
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
            planning_phase,
            daily_token_budget,
            stall_timeout_minutes,
            total_token_budget,
            id,
        ],
    )
    .map_err(|e| format!("更新长期目标失败: {e}"))?;

    get_goal(conn, id)?.ok_or_else(|| "读取更新后的长期目标失败".to_string())
}

pub fn delete_goal(conn: &Connection, id: &str) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    if super::all_goal_tasks(conn, id)?
        .iter()
        .any(|t| t.status == "running")
    {
        return Err("请先等待在途任务结束".into());
    }
    conn.execute("UPDATE tasks SET auto_run=0 WHERE goal_id=?1", [id])
        .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE tasks SET goal_id=NULL, milestone_id=NULL WHERE goal_id=?1",
        params![id],
    )
    .map_err(|e| format!("解除任务目标关联失败: {e}"))?;
    conn.execute("DELETE FROM goal_milestones WHERE goal_id=?1", params![id])
        .map_err(|e| format!("删除目标里程碑失败: {e}"))?;
    conn.execute("DELETE FROM goal_events WHERE goal_id=?1", params![id])
        .map_err(|e| format!("删除目标事件失败: {e}"))?;
    conn.execute("DELETE FROM goals WHERE id=?1", params![id])
        .map_err(|e| format!("删除长期目标失败: {e}"))?;
    tx.commit().map_err(|e| e.to_string())
}

/// 查找已启用（active）且到期的长期目标心跳
pub fn list_due_goals(conn: &Connection, now: &str) -> Result<Vec<Goal>, String> {
    let sql = format!(
        "SELECT {GOAL_COLUMNS} FROM goals WHERE status = 'active' AND NOT EXISTS (SELECT 1 FROM goal_custody WHERE goal_id=goals.id AND state<>'local') AND next_heartbeat_at IS NOT NULL AND next_heartbeat_at <= ?1 ORDER BY next_heartbeat_at ASC"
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

pub fn mark_goal_event_wakeup(conn: &Connection, id: &str, wakeup_at: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE goals SET last_event_wakeup_at=?1, updated_at=?1 WHERE id=?2",
        params![wakeup_at, id],
    )
    .map_err(|e| format!("更新长期目标事件唤醒时间失败: {e}"))?;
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

pub fn update_goal_planning_phase(
    conn: &Connection,
    id: &str,
    planning_phase: &str,
) -> Result<(), String> {
    let phase = normalize_planning_phase(Some(planning_phase))?;
    if phase == "completed" {
        return Err("请通过整体验收完成目标".into());
    }
    conn.execute(
        "UPDATE goals SET planning_phase=?1, updated_at=?2 WHERE id=?3",
        params![phase, now_string(), id],
    )
    .map_err(|e| format!("更新长期目标规划阶段失败: {e}"))?;
    Ok(())
}

/// Keep daily telemetry for both policies. Only legacy goals have a daily turn cap.
pub fn consume_goal_turn_budget(conn: &Connection, id: &str, today: &str) -> Result<bool, String> {
    conn.execute("UPDATE goals SET turns_used_today=CASE WHEN turns_date=?1 THEN turns_used_today+1 ELSE 1 END,
        tokens_used_today=CASE WHEN turns_date=?1 THEN tokens_used_today ELSE 0 END,turns_date=?1,updated_at=?3
        WHERE id=?2 AND status='active' AND CASE WHEN total_token_budget IS NOT NULL THEN
        (SELECT COALESCE(SUM(units),0) FROM goal_budget_entries WHERE goal_id=?2 AND kind='token') < total_token_budget
        ELSE turns_date<>?1 OR (turns_used_today<daily_turn_budget AND (daily_token_budget=0 OR tokens_used_today<daily_token_budget)) END",
        params![today,id,now_string()]).map(|changed|changed==1).map_err(|e|e.to_string())
}

/// Record the full metered amount, even when an in-flight call crosses the threshold.
pub fn consume_goal_token_budget(
    conn: &Connection,
    id: &str,
    tokens_delta: i64,
    today: &str,
) -> Result<(i64, bool), String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let n=tx.execute("UPDATE goals SET tokens_used_today=CASE WHEN turns_date=?1 THEN tokens_used_today ELSE 0 END+?2,
        turns_used_today=CASE WHEN turns_date=?1 THEN turns_used_today ELSE 0 END,turns_date=?1,updated_at=?3 WHERE id=?4",
        params![today,tokens_delta.max(0),now_string(),id]).map_err(|e|e.to_string())?;
    if n == 0 {
        return Ok((0, false));
    }
    let result=tx.query_row("SELECT CASE WHEN total_token_budget IS NULL THEN tokens_used_today ELSE
        (SELECT COALESCE(SUM(units),0) FROM goal_budget_entries WHERE goal_id=?1 AND kind='token') END,
        COALESCE(total_token_budget,daily_token_budget) FROM goals WHERE id=?1",[id],|r|{
            let used:i64=r.get(0)?; let limit:i64=r.get(1)?;
            Ok((used,limit>0 && used>=limit))
        }).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(result)
}

// -------------------------------------------------------------------- goal_milestones

pub fn list_goal_milestones(
    conn: &Connection,
    goal_id: &str,
) -> Result<Vec<GoalMilestone>, String> {
    let gid = goal_id.trim();
    if gid.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT {MILESTONE_COLUMNS} FROM goal_milestones WHERE goal_id = ?1 ORDER BY seq ASC, created_at ASC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![gid], milestone_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_goal_milestone(conn: &Connection, id: &str) -> Result<Option<GoalMilestone>, String> {
    let sql = format!("SELECT {MILESTONE_COLUMNS} FROM goal_milestones WHERE id = ?1");
    conn.query_row(&sql, params![id], milestone_from_row)
        .optional()
        .map_err(|e| e.to_string())
}

/// 批量创建或更新目标里程碑（按 `id` 匹配更新，无 `id` 时按新里程碑插入；序号默认按数组位置从 1 递增）。
pub fn upsert_goal_milestones(
    conn: &Connection,
    goal_id: &str,
    items: &[GoalMilestoneInput],
) -> Result<Vec<GoalMilestone>, String> {
    let gid = goal_id.trim();
    if gid.is_empty() {
        return Err("缺少 goal_id".to_string());
    }
    if get_goal(conn, gid)?.is_none() {
        return Err(format!("长期目标不存在: {gid}"));
    }
    let now = now_string();
    for (idx, item) in items.iter().enumerate() {
        let title = item.title.trim();
        if title.is_empty() {
            return Err(format!("第 {} 个里程碑标题不能为空", idx + 1));
        }
        let seq = item.seq.unwrap_or((idx + 1) as i64).max(1);
        let status = normalize_milestone_status(item.status.as_deref())?;
        if matches!(status.as_str(), "completed" | "verifying") {
            return Err("请通过里程碑验收流程变更状态".into());
        }
        let verify_cmd = item
            .verify_cmd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let blocked_reason = item
            .blocked_reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let owner_employee_id = item
            .owner_employee_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let reviewer_employee_id = item
            .reviewer_employee_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let existing = match item.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(mid) => get_goal_milestone(conn, mid)?,
            None => None,
        };

        if let Some(prev) = existing {
            if prev.goal_id != gid {
                return Err(format!("里程碑 {} 不属于目标 {gid}", prev.id));
            }
            let completed_at = if status == "completed" {
                prev.completed_at.or_else(|| Some(now.clone()))
            } else {
                None
            };
            let eff_owner = if item.owner_employee_id.is_some() {
                owner_employee_id
            } else {
                prev.owner_employee_id
            };
            let eff_reviewer = if item.reviewer_employee_id.is_some() {
                reviewer_employee_id
            } else {
                prev.reviewer_employee_id
            };
            let eff_require_review = item.require_review.unwrap_or(prev.require_review);
            let eff_baselines = item
                .baseline_artifacts
                .as_ref()
                .unwrap_or(&prev.baseline_artifacts);
            let baselines_json =
                serde_json::to_string(eff_baselines).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                "UPDATE goal_milestones SET seq=?1, title=?2, description=?3, acceptance_criteria=?4, verify_cmd=?5, status=?6, blocked_reason=?7, completed_at=?8, updated_at=?9, owner_employee_id=?10, reviewer_employee_id=?11, require_review=?12, baseline_artifacts=?13 WHERE id=?14",
                params![
                    seq,
                    title,
                    item.description.trim(),
                    item.acceptance_criteria.trim(),
                    verify_cmd,
                    status,
                    blocked_reason,
                    completed_at,
                    now,
                    eff_owner,
                    eff_reviewer,
                    if eff_require_review { 1 } else { 0 },
                    baselines_json,
                    prev.id,
                ],
            )
            .map_err(|e| format!("更新目标里程碑失败: {e}"))?;
        } else {
            let mid = item
                .id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let completed_at = if status == "completed" {
                Some(now.clone())
            } else {
                None
            };
            let eff_require_review = item.require_review.unwrap_or(false);
            let baselines_json = item
                .baseline_artifacts
                .as_ref()
                .and_then(|v| serde_json::to_string(v).ok())
                .unwrap_or_else(|| "[]".to_string());
            conn.execute(
                "INSERT INTO goal_milestones (id, goal_id, seq, title, description, acceptance_criteria, verify_cmd, status, blocked_reason, completed_at, created_at, updated_at, owner_employee_id, reviewer_employee_id, require_review, review_task_id, baseline_artifacts)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, NULL, ?16)",
                params![
                    mid,
                    gid,
                    seq,
                    title,
                    item.description.trim(),
                    item.acceptance_criteria.trim(),
                    verify_cmd,
                    status,
                    blocked_reason,
                    completed_at,
                    now,
                    now,
                    owner_employee_id,
                    reviewer_employee_id,
                    if eff_require_review { 1 } else { 0 },
                    baselines_json,
                ],
            )
            .map_err(|e| format!("创建目标里程碑失败: {e}"))?;
        }
    }
    list_goal_milestones(conn, gid)
}

pub fn update_goal_milestone_status(
    conn: &Connection,
    id: &str,
    status: &str,
    blocked_reason: Option<&str>,
) -> Result<GoalMilestone, String> {
    let normalized = normalize_milestone_status(Some(status))?;
    let existing =
        get_goal_milestone(conn, id)?.ok_or_else(|| format!("目标里程碑不存在: {id}"))?;
    let now = now_string();
    let completed_at = if normalized == "completed" {
        existing.completed_at.or_else(|| Some(now.clone()))
    } else {
        None
    };
    let reason = blocked_reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    conn.execute(
        "UPDATE goal_milestones SET status=?1, blocked_reason=?2, completed_at=?3, updated_at=?4 WHERE id=?5",
        params![normalized, reason, completed_at, now, id],
    )
    .map_err(|e| format!("更新目标里程碑状态失败: {e}"))?;
    get_goal_milestone(conn, id)?.ok_or_else(|| "读取更新后的目标里程碑失败".to_string())
}

pub fn delete_goal_milestone(conn: &Connection, id: &str) -> Result<(), String> {
    let mid = id.trim();
    if mid.is_empty() {
        return Err("缺少 milestone_id".to_string());
    }
    if conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE milestone_id=?1)",
            [mid],
            |r| r.get::<_, bool>(0),
        )
        .map_err(|e| e.to_string())?
    {
        return Err("里程碑已有任务，不能直接删除".into());
    }
    conn.execute(
        "UPDATE tasks SET milestone_id = NULL WHERE milestone_id = ?1",
        params![mid],
    )
    .map_err(|e| format!("解除任务里程碑关联失败: {e}"))?;
    conn.execute("DELETE FROM goal_milestones WHERE id = ?1", params![mid])
        .map_err(|e| format!("删除目标里程碑失败: {e}"))?;
    Ok(())
}

// -------------------------------------------------------------------- goal_events

pub fn record_goal_event(
    conn: &Connection,
    goal_id: &str,
    event_type: &str,
    source_task_id: Option<&str>,
    payload_json: &str,
) -> Result<GoalEvent, String> {
    let gid = goal_id.trim();
    if gid.is_empty() {
        return Err("缺少 goal_id".to_string());
    }
    let et = event_type.trim();
    if et.is_empty() {
        return Err("缺少 event_type".to_string());
    }
    let now = now_string();
    let ev = GoalEvent {
        id: uuid::Uuid::new_v4().to_string(),
        goal_id: gid.to_string(),
        event_type: et.to_string(),
        source_task_id: source_task_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        payload_json: if payload_json.trim().is_empty() {
            "{}".to_string()
        } else {
            payload_json.to_string()
        },
        handled: false,
        created_at: now,
        handled_at: None,
    };
    conn.execute(
        "INSERT INTO goal_events (id, goal_id, event_type, source_task_id, payload_json, handled, created_at, handled_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, NULL)",
        params![
            ev.id,
            ev.goal_id,
            ev.event_type,
            ev.source_task_id,
            ev.payload_json,
            ev.created_at,
        ],
    )
    .map_err(|e| format!("记录目标事件失败: {e}"))?;
    Ok(ev)
}

pub fn list_unhandled_goal_events(
    conn: &Connection,
    goal_id: Option<&str>,
    limit: i64,
) -> Result<Vec<GoalEvent>, String> {
    let cap = limit.clamp(1, 200);
    match goal_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(gid) => {
            // Routine handoffs can be deferred while local work runs. Keep urgent
            // events visible even when deferred entries fill the first page.
            let sql = format!(
                "SELECT {EVENT_COLUMNS} FROM goal_events WHERE goal_id = ?1 AND handled = 0
                 AND (lease_until IS NULL OR lease_until<=datetime('now','localtime'))
                 ORDER BY CASE WHEN (SELECT total_token_budget FROM goals WHERE id=?1) IS NOT NULL
                    AND event_type IN ('milestone_verified','task_done','milestone_review_requested')
                    THEN 1 ELSE 0 END, created_at ASC, rowid ASC LIMIT ?2"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![gid, cap], event_from_row)
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())
        }
        None => {
            let sql = format!(
                "SELECT {EVENT_COLUMNS} FROM goal_events WHERE handled = 0 AND (lease_until IS NULL OR lease_until<=datetime('now','localtime')) ORDER BY created_at ASC LIMIT ?1"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![cap], event_from_row)
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())
        }
    }
}

pub fn mark_goal_events_handled(conn: &Connection, event_ids: &[String]) -> Result<usize, String> {
    if event_ids.is_empty() {
        return Ok(0);
    }
    let now = now_string();
    let mut updated = 0usize;
    for id in event_ids {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            continue;
        }
        updated += conn
            .execute(
                "UPDATE goal_events SET handled = 1, handled_at = ?1 WHERE id = ?2 AND handled = 0",
                params![now, trimmed],
            )
            .map_err(|e| format!("标记目标事件已处理失败: {e}"))?;
    }
    Ok(updated)
}

/// 按时间倒序读取指定长期目标的近期事件流（含已处理与未处理，供前端看板审计展示）
pub fn list_recent_goal_events(
    conn: &Connection,
    goal_id: &str,
    limit: i64,
) -> Result<Vec<GoalEvent>, String> {
    let gid = goal_id.trim();
    if gid.is_empty() {
        return Ok(Vec::new());
    }
    let cap = limit.clamp(1, 200);
    let sql = format!(
        "SELECT {EVENT_COLUMNS} FROM goal_events WHERE goal_id = ?1 ORDER BY created_at DESC LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![gid, cap], event_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 查询所有存在未处理事件（handled = 0）且处于 active 状态的长期目标
pub fn list_goals_with_pending_events(conn: &Connection) -> Result<Vec<Goal>, String> {
    let today = today_date_string();
    let sql = format!(
        "SELECT {GOAL_COLUMNS} FROM goals WHERE status = 'active' AND NOT EXISTS (SELECT 1 FROM goal_custody WHERE goal_id=goals.id AND state<>'local') AND id IN (SELECT DISTINCT goal_id FROM goal_events WHERE handled = 0) ORDER BY updated_at ASC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], goal_from_row)
        .map_err(|e| e.to_string())?;
    let mut goals = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    for g in &mut goals {
        if g.turns_date != today {
            g.turns_used_today = 0;
            g.tokens_used_today = 0;
        }
    }
    Ok(goals)
}

impl Goal {
    pub fn turn_limit_reached(&self, today: &str) -> bool {
        self.total_token_budget.is_none()
            && self.turns_date == today
            && self.turns_used_today >= self.daily_turn_budget
    }
    pub fn budget_notice(&self) -> &'static str {
        if self.total_token_budget.is_some() {
            "目标总预算已用完，请调整总预算并重新审批后继续"
        } else {
            "今日目标 Token 预算已用完，次日自动恢复"
        }
    }
    pub fn budget_summary(&self) -> String {
        if let Some(limit) = self.total_token_budget {
            format!(
                "累计协作 {} 轮，已用 {} / {} Token，剩余 {}",
                self.total_turns_used,
                self.total_tokens_used,
                limit,
                (limit - self.total_tokens_used).max(0)
            )
        } else {
            format!(
                "今日协作 {} / {} 轮，已用 {} Token，日预算 {}",
                self.turns_used_today,
                self.daily_turn_budget,
                self.tokens_used_today,
                if self.daily_token_budget > 0 {
                    self.daily_token_budget.to_string()
                } else {
                    "不限".into()
                }
            )
        }
    }
}

pub fn is_goal_token_budget_exceeded(goal: &Goal, today: &str) -> bool {
    if let Some(limit) = goal.total_token_budget {
        return goal.total_tokens_used >= limit;
    }
    goal.daily_token_budget > 0
        && goal.turns_date == today
        && goal.tokens_used_today >= goal.daily_token_budget
}

/// 判断事件驱动唤醒是否仍处于冷却窗口内（防多任务同时完成时的唤醒风暴）
pub fn is_goal_event_wakeup_cooling_down(
    last_event_wakeup_at: Option<&str>,
    now_str: &str,
    cooldown_secs: i64,
) -> bool {
    if cooldown_secs <= 0 {
        return false;
    }
    let Some(last) = last_event_wakeup_at
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let Ok(last_dt) = chrono::NaiveDateTime::parse_from_str(last, "%Y-%m-%d %H:%M:%S") else {
        return false;
    };
    let Ok(now_dt) = chrono::NaiveDateTime::parse_from_str(now_str.trim(), "%Y-%m-%d %H:%M:%S")
    else {
        return false;
    };
    let elapsed = (now_dt - last_dt).num_seconds();
    elapsed >= 0 && elapsed < cooldown_secs
}

pub fn set_goal_milestone_review_task(
    conn: &Connection,
    milestone_id: &str,
    review_task_id: Option<&str>,
) -> Result<(), String> {
    let clean = review_task_id.map(str::trim).filter(|s| !s.is_empty());
    conn.execute(
        "UPDATE goal_milestones SET review_task_id=?1, updated_at=?2 WHERE id=?3",
        params![clean, now_string(), milestone_id],
    )
    .map_err(|e| format!("更新里程碑验收任务关联失败: {e}"))?;
    Ok(())
}

pub fn set_goal_milestone_baselines(
    conn: &Connection,
    milestone_id: &str,
    baselines: &[MilestoneBaselineArtifact],
) -> Result<GoalMilestone, String> {
    let json_str = serde_json::to_string(baselines).unwrap_or_else(|_| "[]".to_string());
    conn.execute(
        "UPDATE goal_milestones SET baseline_artifacts=?1, updated_at=?2 WHERE id=?3",
        params![json_str, now_string(), milestone_id],
    )
    .map_err(|e| format!("更新里程碑基线产物失败: {e}"))?;
    get_goal_milestone(conn, milestone_id)?
        .ok_or_else(|| format!("目标里程碑不存在: {milestone_id}"))
}

pub fn mark_goal_stall_alert(conn: &Connection, id: &str, alert_at: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE goals SET last_stall_alert_at=?1, updated_at=?1 WHERE id=?2",
        params![alert_at, id],
    )
    .map_err(|e| format!("更新长期目标停滞告警时间失败: {e}"))?;
    Ok(())
}

pub fn set_goal_final_report_path(
    conn: &Connection,
    id: &str,
    path: Option<&str>,
) -> Result<(), String> {
    let clean = path.map(str::trim).filter(|s| !s.is_empty());
    conn.execute(
        "UPDATE goals SET final_report_path=?1, updated_at=?2 WHERE id=?3",
        params![clean, now_string(), id],
    )
    .map_err(|e| format!("更新长期目标终版交付报告路径失败: {e}"))?;
    Ok(())
}

pub fn complete_goal_verification_db(conn: &Connection, id: &str) -> Result<Goal, String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    crate::goal_engine::check_final(conn, id)?;
    conn.execute(
        "INSERT INTO goal_verdicts VALUES(?1,?2,?3,?4)",
        params![
            id,
            crate::goal_engine::policy::revision(conn, id)?,
            crate::goal_engine::board(conn, id)?.to_string(),
            now_string()
        ],
    )
    .map_err(|e| e.to_string())?;
    let existing = get_goal(conn, id)?.ok_or_else(|| format!("长期目标不存在: {id}"))?;
    let now = now_string();
    conn.execute(
        "UPDATE goals SET planning_phase='completed', status='completed', next_heartbeat_at=NULL, updated_at=?1 WHERE id=?2",
        params![now, id],
    )
    .map_err(|e| format!("标记长期目标验收完成失败: {e}"))?;
    let _ = record_goal_event(
        conn,
        id,
        "goal_completed",
        None,
        &serde_json::json!({ "title": existing.title, "finalReportPath": existing.final_report_path })
            .to_string(),
    );
    tx.commit().map_err(|e| e.to_string())?;
    get_goal(conn, id)?.ok_or_else(|| "读取已完成长期目标失败".to_string())
}

/// 本机负责的执行中目标。停滞告警开关不影响派工和按日建单。
pub fn list_active_executing_goals(conn: &Connection) -> Result<Vec<Goal>, String> {
    let today = today_date_string();
    let sql = format!(
        "SELECT {GOAL_COLUMNS} FROM goals WHERE status = 'active' AND NOT EXISTS (SELECT 1 FROM goal_custody WHERE goal_id=goals.id AND state<>'local') AND planning_phase = 'executing' ORDER BY updated_at ASC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], goal_from_row)
        .map_err(|e| e.to_string())?;
    let mut goals = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    for g in &mut goals {
        if g.turns_date != today {
            g.turns_used_today = 0;
            g.tokens_used_today = 0;
        }
    }
    Ok(goals)
}

/// 列出目标下所有已完成里程碑冻结的权威基线产物（按里程碑序号升序）
pub fn list_completed_milestone_baselines(
    conn: &Connection,
    goal_id: &str,
) -> Result<Vec<(GoalMilestone, MilestoneBaselineArtifact)>, String> {
    let milestones = list_goal_milestones(conn, goal_id)?;
    let mut out = Vec::new();
    for m in milestones {
        if m.status != "completed" || m.baseline_artifacts.is_empty() {
            continue;
        }
        for art in m.baseline_artifacts.clone() {
            out.push((m.clone(), art));
        }
    }
    Ok(out)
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
                project_id: None,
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
                planning_phase: Some("planning".to_string()),
                daily_token_budget: Some(50_000),
                total_token_budget: None,
                stall_timeout_minutes: None,
            },
        )
        .expect("创建长期目标应成功");

        assert_eq!(created.status, "active");
        assert_eq!(created.max_hops, 3);
        assert_eq!(created.daily_turn_budget, 2);
        assert_eq!(created.planning_phase, "planning");
        assert_eq!(created.daily_token_budget, 50_000);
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

        // 验证 Token 预算累计与超限判定
        let (used1, exceeded1) =
            consume_goal_token_budget(&conn, &created.id, 30_000, "2026-12-25").unwrap();
        assert_eq!(used1, 30_000);
        assert!(!exceeded1);
        let (used2, exceeded2) =
            consume_goal_token_budget(&conn, &created.id, 25_000, "2026-12-25").unwrap();
        assert_eq!(used2, 55_000);
        assert!(exceeded2);

        // 验证活状态与规划阶段更新
        update_goal_state(&conn, &created.id, "阶段二：已完成建表，等待联调").unwrap();
        update_goal_planning_phase(&conn, &created.id, "executing").unwrap();
        let loaded = get_goal(&conn, &created.id).unwrap().unwrap();
        assert_eq!(loaded.current_state, "阶段二：已完成建表，等待联调");
        assert_eq!(loaded.planning_phase, "executing");

        delete_goal(&conn, &created.id).unwrap();
        assert!(get_goal(&conn, &created.id).unwrap().is_none());
    }

    #[test]
    fn goal_milestones_tasks_and_events_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("goal_milestones.db")).unwrap();

        let goal = insert_goal(
            &conn,
            &GoalInput {
                project_id: None,
                title: "重构账务对账引擎".to_string(),
                description: "拆分里程碑并强绑定子任务".to_string(),
                success_criteria: "全部里程碑验收通过".to_string(),
                status: Some("active".to_string()),
                group_id: "grp-1".to_string(),
                owner_employee_id: "emp-jase".to_string(),
                work_dir: Some("/tmp/erp".to_string()),
                schedule_kind: Some("daily".to_string()),
                schedule_value: Some("09:00".to_string()),
                max_hops: Some(3),
                daily_turn_budget: Some(10),
                current_state: None,
                planning_phase: Some("executing".to_string()),
                daily_token_budget: None,
                total_token_budget: None,
                stall_timeout_minutes: None,
            },
        )
        .unwrap();

        let milestones = upsert_goal_milestones(
            &conn,
            &goal.id,
            &[
                GoalMilestoneInput {
                    id: None,
                    seq: Some(1),
                    title: "设计数据表与迁移".to_string(),
                    description: "完成 schema v25".to_string(),
                    acceptance_criteria: "迁移测试全绿".to_string(),
                    verify_cmd: Some("cargo test migrations".to_string()),
                    status: Some("in_progress".to_string()),
                    blocked_reason: None,
                    owner_employee_id: None,
                    reviewer_employee_id: None,
                    require_review: None,
                    baseline_artifacts: None,
                },
                GoalMilestoneInput {
                    id: None,
                    seq: Some(2),
                    title: "补齐 MCP 看板工具".to_string(),
                    description: "实现 get_goal_board".to_string(),
                    acceptance_criteria: "MCP 单测全绿".to_string(),
                    verify_cmd: None,
                    status: None,
                    blocked_reason: None,
                    owner_employee_id: None,
                    reviewer_employee_id: None,
                    require_review: None,
                    baseline_artifacts: None,
                },
            ],
        )
        .unwrap();
        assert_eq!(milestones.len(), 2);
        assert_eq!(milestones[0].seq, 1);
        assert_eq!(milestones[0].status, "in_progress");
        assert_eq!(milestones[1].status, "pending");

        // 更新已有里程碑
        let m1_id = milestones[0].id.clone();
        let updated_m1 = update_goal_milestone_status(&conn, &m1_id, "completed", None).unwrap();
        assert_eq!(updated_m1.status, "completed");
        assert!(updated_m1.completed_at.is_some());

        // 任务强绑定 goal_id / milestone_id
        let mut t = db::Task::new(
            "实现迁移脚本".to_string(),
            "写入 v25".to_string(),
            None,
            true,
            Vec::new(),
        );
        t.goal_id = Some(goal.id.clone());
        t.milestone_id = Some(m1_id.clone());
        db::insert_task(&conn, &t).unwrap();

        let linked = db::list_tasks_by_goal(&conn, &goal.id, 20).unwrap();
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].goal_id.as_deref(), Some(goal.id.as_str()));
        assert_eq!(linked[0].milestone_id.as_deref(), Some(m1_id.as_str()));

        // 事件记录与消费
        let ev = record_goal_event(
            &conn,
            &goal.id,
            "task_done",
            Some(&t.id),
            r#"{"status":"done"}"#,
        )
        .unwrap();
        let pending = list_unhandled_goal_events(&conn, Some(&goal.id), 10).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, ev.id);

        let marked = mark_goal_events_handled(&conn, std::slice::from_ref(&ev.id)).unwrap();
        assert_eq!(marked, 1);
        assert!(list_unhandled_goal_events(&conn, Some(&goal.id), 10)
            .unwrap()
            .is_empty());

        // 验证任务终态变更自动写入 goal_events 并被 list_goals_with_pending_events 检出
        db::set_task_status(&conn, &t.id, "waiting_review", Some(100)).unwrap();
        let review_events = list_unhandled_goal_events(&conn, Some(&goal.id), 10).unwrap();
        assert_eq!(review_events.len(), 1);
        assert_eq!(review_events[0].event_type, "task_waiting_review");
        mark_goal_events_handled(&conn, &[review_events[0].id.clone()]).unwrap();
        db::apply_review(&conn, &t.id, true, "人工验收通过").unwrap();
        let pending_goals = list_goals_with_pending_events(&conn).unwrap();
        assert_eq!(pending_goals.len(), 1);
        assert_eq!(pending_goals[0].id, goal.id);
        let auto_events = list_unhandled_goal_events(&conn, Some(&goal.id), 10).unwrap();
        assert_eq!(auto_events.len(), 1);
        assert_eq!(auto_events[0].event_type, "task_done");
        assert_eq!(
            auto_events[0].source_task_id.as_deref(),
            Some(t.id.as_str())
        );

        // 验证冷却窗口与 Token 预算判定
        assert!(is_goal_event_wakeup_cooling_down(
            Some("2026-12-25 10:00:00"),
            "2026-12-25 10:00:45",
            60
        ));
        assert!(!is_goal_event_wakeup_cooling_down(
            Some("2026-12-25 10:00:00"),
            "2026-12-25 10:01:05",
            60
        ));

        // 验证近期事件审计读取与单里程碑删除
        let recent_ev = list_recent_goal_events(&conn, &goal.id, 10).unwrap();
        assert_eq!(recent_ev.len(), 3);
        assert!(recent_ev
            .iter()
            .any(|e| e.event_type == "task_waiting_review"));
        assert!(recent_ev.iter().any(|e| e.event_type == "task_done"));
        let m2_id = milestones[1].id.clone();
        delete_goal_milestone(&conn, &m2_id).unwrap();
        assert_eq!(list_goal_milestones(&conn, &goal.id).unwrap().len(), 1);

        // 删除目标应清理里程碑与事件，并解除任务关联
        delete_goal(&conn, &goal.id).unwrap();
        assert!(list_goal_milestones(&conn, &goal.id).unwrap().is_empty());
        let orphan_task = db::get_task(&conn, &t.id).unwrap().unwrap();
        assert!(orphan_task.goal_id.is_none());
        assert!(orphan_task.milestone_id.is_none());
    }
}
