use chrono::{Datelike, Duration, Local, NaiveTime, TimeZone, Weekday};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::now_string;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trigger {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// "daily"（每日 HH:MM）、"interval"（每隔 N 分钟）或 "weekly"（每周如 "1,3,5 09:30" / "workdays 09:00"）
    pub schedule_kind: String,
    pub schedule_value: String,
    pub task_title: String,
    pub task_description: String,
    pub assigned_tool: Option<String>,
    pub work_dir: Option<String>,
    pub verify_cmd: Option<String>,
    pub auto_run: bool,
    pub auto_approve: bool,
    pub max_retries: i64,
    pub priority: i64,
    pub tags: Vec<String>,
    pub context_doc_ids: Vec<String>,
    #[serde(default)]
    pub playbook_id: Option<String>,
    #[serde(default)]
    pub employee_id: Option<String>,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

const TRIGGER_COLUMNS: &str = "id, name, enabled, schedule_kind, schedule_value, task_title, COALESCE(task_description,''), assigned_tool, work_dir, verify_cmd, auto_run, auto_approve, COALESCE(max_retries,0), COALESCE(priority,0), COALESCE(tags,'[]'), last_run_at, next_run_at, COALESCE(created_at,''), COALESCE(updated_at,''), COALESCE(context_doc_ids,'[]'), playbook_id, employee_id";

fn trigger_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Trigger> {
    let tags_raw: String = row.get(14)?;
    let docs_raw: String = row.get(19)?;
    Ok(Trigger {
        id: row.get(0)?,
        name: row.get(1)?,
        enabled: row.get::<_, i64>(2)? != 0,
        schedule_kind: row.get(3)?,
        schedule_value: row.get(4)?,
        task_title: row.get(5)?,
        task_description: row.get(6)?,
        assigned_tool: row.get(7)?,
        work_dir: row.get(8)?,
        verify_cmd: row.get(9)?,
        auto_run: row.get::<_, i64>(10)? != 0,
        auto_approve: row.get::<_, i64>(11)? != 0,
        max_retries: row.get(12)?,
        priority: row.get(13)?,
        tags: serde_json::from_str(&tags_raw).unwrap_or_default(),
        context_doc_ids: serde_json::from_str(&docs_raw).unwrap_or_default(),
        playbook_id: row.get(20)?,
        employee_id: row.get(21)?,
        last_run_at: row.get(15)?,
        next_run_at: row.get(16)?,
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
    })
}

fn parse_weekly_days(spec: &str) -> Result<Vec<Weekday>, String> {
    let lower = spec.trim().to_ascii_lowercase();
    if lower == "workdays" || lower == "weekdays" {
        return Ok(vec![
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
        ]);
    }
    if lower == "weekends" {
        return Ok(vec![Weekday::Sat, Weekday::Sun]);
    }
    let mut days = Vec::new();
    for part in lower.split([',', '、', ';']) {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        let wd = match token {
            "1" | "mon" | "monday" | "周一" => Weekday::Mon,
            "2" | "tue" | "tuesday" | "周二" => Weekday::Tue,
            "3" | "wed" | "wednesday" | "周三" => Weekday::Wed,
            "4" | "thu" | "thursday" | "周四" => Weekday::Thu,
            "5" | "fri" | "friday" | "周五" => Weekday::Fri,
            "6" | "sat" | "saturday" | "周六" => Weekday::Sat,
            "7" | "0" | "sun" | "sunday" | "周日" | "周天" => Weekday::Sun,
            other => {
                return Err(format!(
                    "无法识别的星期标记「{other}」，请使用 1-7（1=周一…7=周日）或 workdays"
                ));
            }
        };
        if !days.contains(&wd) {
            days.push(wd);
        }
    }
    if days.is_empty() {
        return Err("每周触发至少需要指定一个星期，例如 1,3,5 09:30 或 workdays 09:00".to_string());
    }
    Ok(days)
}

/// 根据调度类型与规则计算下一次触发时间（本地时间 `YYYY-MM-DD HH:MM:SS`）
pub fn compute_next_run(schedule_kind: &str, schedule_value: &str) -> Result<String, String> {
    let now = Local::now();
    match schedule_kind.trim() {
        "daily" => {
            let trimmed = schedule_value.trim();
            let time = NaiveTime::parse_from_str(trimmed, "%H:%M")
                .or_else(|_| NaiveTime::parse_from_str(trimmed, "%H:%M:%S"))
                .map_err(|_| "每日触发时间格式需为 HH:MM，例如 09:00".to_string())?;
            let today_dt = now.date_naive().and_time(time);
            let candidate = Local
                .from_local_datetime(&today_dt)
                .earliest()
                .unwrap_or(now);
            let next = if candidate > now {
                candidate
            } else {
                let tomorrow_dt = (now.date_naive() + Duration::days(1)).and_time(time);
                Local
                    .from_local_datetime(&tomorrow_dt)
                    .earliest()
                    .unwrap_or_else(|| now + Duration::days(1))
            };
            Ok(next.format("%Y-%m-%d %H:%M:%S").to_string())
        }
        "interval" => {
            let mins: i64 = schedule_value
                .trim()
                .parse()
                .map_err(|_| "间隔触发需填写正整数分钟数，例如 60".to_string())?;
            let clamped = mins.clamp(5, 10080);
            let next = now + Duration::minutes(clamped);
            Ok(next.format("%Y-%m-%d %H:%M:%S").to_string())
        }
        "weekly" => {
            let trimmed = schedule_value.trim();
            let mut parts = trimmed.split_whitespace();
            let days_part = parts.next().ok_or_else(|| {
                "每周触发格式需为「星期 时刻」，例如 1,3,5 09:30 或 workdays 18:00".to_string()
            })?;
            let time_part = parts.next().ok_or_else(|| {
                "每周触发缺少时刻（HH:MM），例如 1,3,5 09:30 或 workdays 18:00".to_string()
            })?;
            if parts.next().is_some() {
                return Err("每周触发格式多余，请使用「星期 时刻」，例如 1,3,5 09:30".to_string());
            }
            let days = parse_weekly_days(days_part)?;
            let time = NaiveTime::parse_from_str(time_part, "%H:%M")
                .or_else(|_| NaiveTime::parse_from_str(time_part, "%H:%M:%S"))
                .map_err(|_| "每周触发时刻格式需为 HH:MM，例如 09:30".to_string())?;
            for offset in 0..=7 {
                let date = now.date_naive() + Duration::days(offset);
                if !days.contains(&date.weekday()) {
                    continue;
                }
                let dt = date.and_time(time);
                if let Some(candidate) = Local.from_local_datetime(&dt).earliest() {
                    if candidate > now {
                        return Ok(candidate.format("%Y-%m-%d %H:%M:%S").to_string());
                    }
                }
            }
            Err("无法计算下一次每周触发时间，请检查星期与时刻配置".to_string())
        }
        other => Err(format!(
            "不支持的触发周期类型 {other}，可选 daily、interval 或 weekly"
        )),
    }
}

pub fn list_triggers(conn: &Connection) -> Result<Vec<Trigger>, String> {
    let sql = format!("SELECT {TRIGGER_COLUMNS} FROM triggers ORDER BY created_at DESC");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], trigger_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_trigger(conn: &Connection, id: &str) -> Result<Option<Trigger>, String> {
    let sql = format!("SELECT {TRIGGER_COLUMNS} FROM triggers WHERE id = ?1");
    conn.query_row(&sql, params![id], trigger_from_row)
        .optional()
        .map_err(|e| e.to_string())
}

pub fn insert_trigger(conn: &Connection, trigger: &Trigger) -> Result<(), String> {
    let tags_json = serde_json::to_string(&trigger.tags).unwrap_or_else(|_| "[]".to_string());
    let docs_json =
        serde_json::to_string(&trigger.context_doc_ids).unwrap_or_else(|_| "[]".to_string());
    conn.execute(
        "INSERT INTO triggers (id, name, enabled, schedule_kind, schedule_value, task_title, task_description, assigned_tool, work_dir, verify_cmd, auto_run, auto_approve, max_retries, priority, tags, last_run_at, next_run_at, created_at, updated_at, context_doc_ids, playbook_id, employee_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
        params![
            trigger.id,
            trigger.name,
            if trigger.enabled { 1 } else { 0 },
            trigger.schedule_kind,
            trigger.schedule_value,
            trigger.task_title,
            trigger.task_description,
            trigger.assigned_tool,
            trigger.work_dir,
            trigger.verify_cmd,
            if trigger.auto_run { 1 } else { 0 },
            if trigger.auto_approve { 1 } else { 0 },
            trigger.max_retries.clamp(0, 5),
            trigger.priority.clamp(0, 2),
            tags_json,
            trigger.last_run_at,
            trigger.next_run_at,
            trigger.created_at,
            trigger.updated_at,
            docs_json,
            trigger.playbook_id,
            trigger.employee_id
        ],
    )
    .map_err(|e| format!("创建定时触发器失败: {e}"))?;
    Ok(())
}

pub fn update_trigger(conn: &Connection, trigger: &Trigger) -> Result<(), String> {
    let tags_json = serde_json::to_string(&trigger.tags).unwrap_or_else(|_| "[]".to_string());
    let docs_json =
        serde_json::to_string(&trigger.context_doc_ids).unwrap_or_else(|_| "[]".to_string());
    conn.execute(
        "UPDATE triggers SET name=?1, enabled=?2, schedule_kind=?3, schedule_value=?4, task_title=?5, task_description=?6, assigned_tool=?7, work_dir=?8, verify_cmd=?9, auto_run=?10, auto_approve=?11, max_retries=?12, priority=?13, tags=?14, next_run_at=?15, updated_at=?16, context_doc_ids=?17, playbook_id=?18, employee_id=?19 WHERE id=?20",
        params![
            trigger.name,
            if trigger.enabled { 1 } else { 0 },
            trigger.schedule_kind,
            trigger.schedule_value,
            trigger.task_title,
            trigger.task_description,
            trigger.assigned_tool,
            trigger.work_dir,
            trigger.verify_cmd,
            if trigger.auto_run { 1 } else { 0 },
            if trigger.auto_approve { 1 } else { 0 },
            trigger.max_retries.clamp(0, 5),
            trigger.priority.clamp(0, 2),
            tags_json,
            trigger.next_run_at,
            now_string(),
            docs_json,
            trigger.playbook_id,
            trigger.employee_id,
            trigger.id
        ],
    )
    .map_err(|e| format!("更新定时触发器失败: {e}"))?;
    Ok(())
}

pub fn delete_trigger(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM triggers WHERE id=?1", params![id])
        .map_err(|e| format!("删除定时触发器失败: {e}"))?;
    Ok(())
}

/// 查找已启用且到期（next_run_at <= now）的定时触发器
pub fn list_due_triggers(conn: &Connection, now: &str) -> Result<Vec<Trigger>, String> {
    let sql = format!(
        "SELECT {TRIGGER_COLUMNS} FROM triggers WHERE enabled = 1 AND next_run_at IS NOT NULL AND next_run_at <= ?1 ORDER BY next_run_at ASC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![now], trigger_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn mark_trigger_fired(
    conn: &Connection,
    id: &str,
    last_run_at: &str,
    next_run_at: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE triggers SET last_run_at=?1, next_run_at=?2, updated_at=?1 WHERE id=?3",
        params![last_run_at, next_run_at, id],
    )
    .map_err(|e| format!("更新触发器执行时间失败: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn compute_next_run_validates_daily_interval_and_weekly() {
        let daily = compute_next_run("daily", "09:30").expect("合法每日时间应成功");
        assert_eq!(daily.len(), 19, "输出格式应为 YYYY-MM-DD HH:MM:SS");
        assert!(daily.ends_with("09:30:00"));

        let interval = compute_next_run("interval", "30").expect("合法间隔分钟应成功");
        assert_eq!(interval.len(), 19);

        let weekly = compute_next_run("weekly", "1,3,5 09:30").expect("合法每周规则应成功");
        assert_eq!(weekly.len(), 19);
        assert!(weekly.ends_with("09:30:00"));

        let workdays = compute_next_run("weekly", "workdays 18:00").expect("工作日规则应成功");
        assert!(workdays.ends_with("18:00:00"));

        assert!(
            compute_next_run("daily", "25:99").is_err(),
            "非法时间应报错"
        );
        assert!(
            compute_next_run("interval", "abc").is_err(),
            "非数字间隔应报错"
        );
        assert!(
            compute_next_run("weekly", "Mon").is_err(),
            "缺少时刻的每周规则应报错"
        );
        assert!(
            compute_next_run("weekly", "8 09:00").is_err(),
            "非法星期编号应报错"
        );
        assert!(
            compute_next_run("monthly", "1 09:00").is_err(),
            "不支持的周期类型应报错"
        );
    }

    #[test]
    fn trigger_crud_and_due_detection_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("triggers.db")).unwrap();
        let now = "2026-12-05 10:00:00".to_string();

        let due = Trigger {
            id: "trg-due".to_string(),
            name: "每日晨报".to_string(),
            enabled: true,
            schedule_kind: "daily".to_string(),
            schedule_value: "09:00".to_string(),
            task_title: "生成 {date} 日报".to_string(),
            task_description: "汇总提交记录".to_string(),
            assigned_tool: Some("codex_cli".to_string()),
            work_dir: None,
            verify_cmd: None,
            auto_run: true,
            auto_approve: true,
            max_retries: 1,
            priority: 1,
            tags: vec!["定时任务".to_string()],
            context_doc_ids: vec!["doc-1".to_string()],
            playbook_id: None,
            employee_id: Some("emp-jase".to_string()),
            last_run_at: None,
            next_run_at: Some("2026-12-05 09:00:00".to_string()),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let disabled = Trigger {
            id: "trg-off".to_string(),
            enabled: false,
            ..due.clone()
        };

        insert_trigger(&conn, &due).unwrap();
        insert_trigger(&conn, &disabled).unwrap();

        let all = list_triggers(&conn).unwrap();
        assert_eq!(all.len(), 2);

        let due_list = list_due_triggers(&conn, &now).unwrap();
        assert_eq!(due_list.len(), 1, "只有已启用且到期的触发器应被检出");
        assert_eq!(due_list[0].id, "trg-due");
        assert_eq!(due_list[0].employee_id.as_deref(), Some("emp-jase"));

        mark_trigger_fired(&conn, "trg-due", &now, "2026-12-06 09:00:00").unwrap();
        assert!(
            list_due_triggers(&conn, &now).unwrap().is_empty(),
            "更新下次触发时间后不应重复检出"
        );

        delete_trigger(&conn, "trg-due").unwrap();
        assert!(get_trigger(&conn, "trg-due").unwrap().is_none());
    }
}
