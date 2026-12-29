use std::collections::{BTreeMap, HashMap};

use chrono::{Duration, Local, NaiveDate, NaiveDateTime};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::tasks::WORK_DIR_UNASSIGNED;
use super::Task;

pub const TOOL_UNASSIGNED: &str = "__unassigned__";
pub const TAG_UNTAGGED: &str = "__untagged__";
pub const EMPLOYEE_UNASSIGNED: &str = "__unassigned__";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskBoardFilter {
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub status: Option<String>,
    pub tool_key: Option<String>,
    pub tag: Option<String>,
    pub work_dir: Option<String>,
    pub employee_id: Option<String>,
    pub source: Option<String>,
    pub priority: Option<i64>,
    pub keyword: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskBoardSummary {
    pub total_tasks: i64,
    pub todo_count: i64,
    pub running_count: i64,
    pub waiting_review_count: i64,
    pub done_count: i64,
    pub failed_count: i64,
    pub completion_rate: f64,
    pub first_pass_rate: f64,
    pub auto_run_ratio: f64,
    pub total_runs: i64,
    pub total_exec_seconds: i64,
    pub avg_exec_seconds: i64,
    pub avg_lead_seconds: Option<i64>,
    pub avg_runs_per_done: f64,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DimensionStat {
    pub key: String,
    pub label: String,
    pub task_count: i64,
    pub todo_count: i64,
    pub running_count: i64,
    pub waiting_review_count: i64,
    pub done_count: i64,
    pub failed_count: i64,
    pub run_count: i64,
    pub total_exec_seconds: i64,
    pub avg_exec_seconds: i64,
    pub completion_rate: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDimensionStat {
    pub key: String,
    pub label: String,
    pub mode: String,
    pub task_count: i64,
    pub todo_count: i64,
    pub running_count: i64,
    pub waiting_review_count: i64,
    pub done_count: i64,
    pub failed_count: i64,
    pub run_count: i64,
    pub total_exec_seconds: i64,
    pub avg_exec_seconds: i64,
    pub completion_rate: f64,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyTrendPoint {
    pub date: String,
    pub created_count: i64,
    pub done_count: i64,
    pub exec_seconds: i64,
    pub run_count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskBoardTaskRow {
    pub id: String,
    pub title: String,
    pub status: String,
    pub priority: i64,
    pub assigned_tool: Option<String>,
    pub tool_name: String,
    pub tags: Vec<String>,
    pub work_dir: Option<String>,
    pub auto_run: bool,
    pub retry_count: i64,
    pub run_count: i64,
    pub exec_seconds: i64,
    pub lead_seconds: Option<i64>,
    pub total_tokens: i64,
    pub cost_usd: f64,
    pub created_at: String,
    pub updated_at: String,
    pub reviewed_at: Option<String>,
    pub employee_id: Option<String>,
    pub employee_name: Option<String>,
    pub source_group_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterOption {
    pub key: String,
    pub label: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskBoardOptions {
    pub tools: Vec<FilterOption>,
    pub tags: Vec<FilterOption>,
    pub work_dirs: Vec<FilterOption>,
    pub employees: Vec<FilterOption>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskBoardData {
    pub summary: TaskBoardSummary,
    pub by_status: Vec<DimensionStat>,
    pub by_tool: Vec<ToolDimensionStat>,
    pub by_tag: Vec<DimensionStat>,
    pub by_work_dir: Vec<DimensionStat>,
    pub by_employee: Vec<DimensionStat>,
    pub by_priority: Vec<DimensionStat>,
    pub daily_trend: Vec<DailyTrendPoint>,
    pub tasks: Vec<TaskBoardTaskRow>,
    pub options: TaskBoardOptions,
}

struct RunAgg {
    run_count: i64,
    exec_seconds: i64,
    /// (date YYYY-MM-DD, exec_seconds, run_count)
    daily_exec: Vec<(String, i64)>,
}

struct QuotaAgg {
    tokens: i64,
    cost_usd: f64,
}

fn parse_dt(raw: &str) -> Option<NaiveDateTime> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S"))
        .ok()
}

fn parse_date_prefix(raw: &str) -> Option<NaiveDate> {
    let s = raw.trim();
    if s.len() >= 10 {
        NaiveDate::parse_from_str(&s[..10], "%Y-%m-%d").ok()
    } else {
        None
    }
}

fn normalize_date_from(raw: Option<&str>) -> Option<String> {
    let s = raw.map(str::trim).filter(|v| !v.is_empty())?;
    if s.len() == 10 {
        Some(format!("{s} 00:00:00"))
    } else {
        Some(s.to_string())
    }
}

fn normalize_date_to(raw: Option<&str>) -> Option<String> {
    let s = raw.map(str::trim).filter(|v| !v.is_empty())?;
    if s.len() == 10 {
        Some(format!("{s} 23:59:59"))
    } else {
        Some(s.to_string())
    }
}

fn work_dir_label(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return path.to_string();
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

fn priority_label(priority: i64) -> &'static str {
    match priority {
        2 => "紧急",
        1 => "高优先",
        _ => "普通",
    }
}

fn status_label(status: &str) -> &'static str {
    match status {
        "done" => "已完成",
        "waiting_review" => "待审核",
        "running" => "执行中",
        "todo" => "待办",
        "failed" => "失败",
        _ => "其他",
    }
}

fn resolve_tool_meta(
    tool_key: Option<&str>,
    tool_meta: &HashMap<String, (String, String)>,
) -> (String, String, String) {
    match tool_key.map(str::trim).filter(|s| !s.is_empty()) {
        None => (
            TOOL_UNASSIGNED.to_string(),
            "未分配工具".to_string(),
            "none".to_string(),
        ),
        Some("mcp") => (
            "mcp".to_string(),
            "MCP 客户端".to_string(),
            "mcp".to_string(),
        ),
        Some(key) => {
            if let Some((name, mode)) = tool_meta.get(key) {
                (key.to_string(), name.clone(), mode.clone())
            } else {
                (key.to_string(), key.to_string(), "cli".to_string())
            }
        }
    }
}

fn load_all_tasks(conn: &Connection) -> Result<Vec<Task>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, title, COALESCE(description,''), status, assigned_tool, auto_run,
                    COALESCE(context_doc_ids,'[]'), output_dir, progress, review_note, reviewed_at,
                    COALESCE(created_at,''), COALESCE(updated_at,''), COALESCE(tags,'[]'), work_dir,
                    COALESCE(attachments,'[]'), COALESCE(priority,0), COALESCE(depends_on,'[]'),
                    verify_cmd, COALESCE(auto_approve,0), COALESCE(max_retries,0),
                    COALESCE(retry_count,0), clarification_question, clarification_answer,
                    employee_id, source_group_id, source_message_id,
                    COALESCE(rework_count,0), COALESCE(max_reworks,2),
                    goal_id, milestone_id, project_id, autonomy_mode, revision, blocked, source_key, topic_id, weak_depends_on,scheduled_at
             FROM tasks
             ORDER BY created_at DESC, rowid DESC",
        )
        .map_err(|e| format!("读取任务列表失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            let ctx: String = row.get(6)?;
            let tags: String = row.get(13)?;
            let attachments: String = row.get(15)?;
            let depends_on: String = row.get(17)?;
            Ok(Task {
                id: row.get(0)?,
                title: row.get(1)?,
                description: row.get(2)?,
                status: row.get(3)?,
                assigned_tool: row.get(4)?,
                auto_run: row.get::<_, i64>(5)? != 0,
                context_doc_ids: serde_json::from_str(&ctx).unwrap_or_default(),
                output_dir: row.get(7)?,
                progress: row.get(8)?,
                review_note: row.get(9)?,
                reviewed_at: row.get(10)?,
                created_at: row.get(11)?,
                updated_at: row.get(12)?,
                tags: serde_json::from_str(&tags).unwrap_or_default(),
                work_dir: row.get(14)?,
                attachments: serde_json::from_str(&attachments).unwrap_or_default(),
                priority: row.get(16)?,
                depends_on: serde_json::from_str(&depends_on).unwrap_or_default(),
                verify_cmd: row.get(18)?,
                auto_approve: row.get::<_, i64>(19)? != 0,
                max_retries: row.get(20)?,
                retry_count: row.get(21)?,
                rework_count: row.get(27)?,
                max_reworks: row.get(28)?,
                clarification_question: row.get(22)?,
                clarification_answer: row.get(23)?,
                employee_id: row.get(24)?,
                source_group_id: row.get(25)?,
                source_message_id: row.get(26)?,
                goal_id: row.get(29)?,
                milestone_id: row.get(30)?,
                scheduled_at: row.get(38)?,
                project_id: row.get(31)?,
                autonomy_mode: row.get(32)?,
                revision: row.get(33)?,
                blocked: row.get(34)?,
                source_key: row.get(35)?,
                topic_id: row.get(36)?,
                weak_depends_on: serde_json::from_str(&row.get::<_, String>(37)?)
                    .unwrap_or_default(),
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn load_run_aggregates(
    conn: &Connection,
    running_task_ids: &HashMap<String, bool>,
    now: NaiveDateTime,
) -> Result<HashMap<String, RunAgg>, String> {
    let mut map: HashMap<String, RunAgg> = HashMap::new();
    let mut stmt = conn
        .prepare("SELECT task_id, started_at, finished_at FROM task_runs")
        .map_err(|e| format!("读取执行记录失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (task_id, started_raw, finished_raw) = row.map_err(|e| e.to_string())?;
        let is_running = running_task_ids.get(&task_id).copied().unwrap_or(false);
        let started_dt = started_raw.as_deref().and_then(parse_dt);
        let finished_dt = finished_raw.as_deref().and_then(parse_dt);
        let secs = match (started_dt, finished_dt) {
            (Some(s), Some(f)) => (f - s).num_seconds().max(0),
            (Some(s), None) if is_running => (now - s).num_seconds().max(0),
            _ => 0,
        };
        let day = started_raw
            .as_deref()
            .and_then(parse_date_prefix)
            .map(|d| d.format("%Y-%m-%d").to_string());
        let entry = map.entry(task_id).or_insert_with(|| RunAgg {
            run_count: 0,
            exec_seconds: 0,
            daily_exec: Vec::new(),
        });
        entry.run_count += 1;
        entry.exec_seconds += secs;
        if let Some(d) = day {
            entry.daily_exec.push((d, secs));
        }
    }
    Ok(map)
}

fn load_quota_aggregates(conn: &Connection) -> Result<HashMap<String, QuotaAgg>, String> {
    let mut map: HashMap<String, QuotaAgg> = HashMap::new();
    let mut stmt = conn
        .prepare(
            "SELECT task_id, COALESCE(SUM(input_tokens + output_tokens), 0),
                    COALESCE(SUM(estimated_cost_usd), 0.0)
             FROM quota_logs
             WHERE task_id IS NOT NULL AND task_id != ''
             GROUP BY task_id",
        )
        .map_err(|e| format!("读取任务用量统计失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, f64>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (task_id, tokens, cost_usd) = row.map_err(|e| e.to_string())?;
        map.insert(task_id, QuotaAgg { tokens, cost_usd });
    }
    Ok(map)
}

#[derive(Default)]
struct DimAcc {
    label: String,
    mode: String,
    task_count: i64,
    todo_count: i64,
    running_count: i64,
    waiting_review_count: i64,
    done_count: i64,
    failed_count: i64,
    run_count: i64,
    ran_task_count: i64,
    total_exec_seconds: i64,
    total_tokens: i64,
    total_cost_usd: f64,
}

impl DimAcc {
    fn add_task(&mut self, row: &TaskBoardTaskRow) {
        self.task_count += 1;
        match row.status.as_str() {
            "todo" => self.todo_count += 1,
            "running" => self.running_count += 1,
            "waiting_review" => self.waiting_review_count += 1,
            "done" => self.done_count += 1,
            "failed" => self.failed_count += 1,
            _ => {}
        }
        self.run_count += row.run_count;
        if row.run_count > 0 {
            self.ran_task_count += 1;
        }
        self.total_exec_seconds += row.exec_seconds;
        self.total_tokens += row.total_tokens;
        self.total_cost_usd += row.cost_usd;
    }

    fn into_dimension(self, key: String) -> DimensionStat {
        let avg_exec_seconds = if self.ran_task_count > 0 {
            self.total_exec_seconds / self.ran_task_count
        } else {
            0
        };
        let completion_rate = if self.task_count > 0 {
            self.done_count as f64 / self.task_count as f64
        } else {
            0.0
        };
        DimensionStat {
            key,
            label: self.label,
            task_count: self.task_count,
            todo_count: self.todo_count,
            running_count: self.running_count,
            waiting_review_count: self.waiting_review_count,
            done_count: self.done_count,
            failed_count: self.failed_count,
            run_count: self.run_count,
            total_exec_seconds: self.total_exec_seconds,
            avg_exec_seconds,
            completion_rate,
        }
    }

    fn into_tool_dimension(self, key: String) -> ToolDimensionStat {
        let avg_exec_seconds = if self.ran_task_count > 0 {
            self.total_exec_seconds / self.ran_task_count
        } else {
            0
        };
        let completion_rate = if self.task_count > 0 {
            self.done_count as f64 / self.task_count as f64
        } else {
            0.0
        };
        ToolDimensionStat {
            key,
            label: self.label,
            mode: self.mode,
            task_count: self.task_count,
            todo_count: self.todo_count,
            running_count: self.running_count,
            waiting_review_count: self.waiting_review_count,
            done_count: self.done_count,
            failed_count: self.failed_count,
            run_count: self.run_count,
            total_exec_seconds: self.total_exec_seconds,
            avg_exec_seconds,
            completion_rate,
            total_tokens: self.total_tokens,
            total_cost_usd: self.total_cost_usd,
        }
    }
}

fn resolve_employee_meta(
    employee_id: Option<&str>,
    emp_meta: &HashMap<String, String>,
) -> (String, String) {
    match employee_id.map(str::trim).filter(|s| !s.is_empty()) {
        None => (EMPLOYEE_UNASSIGNED.to_string(), "未指派员工".to_string()),
        Some(id) => {
            let label = emp_meta
                .get(id)
                .cloned()
                .unwrap_or_else(|| format!("员工({id})"));
            (id.to_string(), label)
        }
    }
}

fn build_options(
    tasks: &[Task],
    tool_meta: &HashMap<String, (String, String)>,
    emp_meta: &HashMap<String, String>,
) -> TaskBoardOptions {
    let mut tool_counts: HashMap<String, (String, i64)> = HashMap::new();
    let mut tag_counts: HashMap<String, (String, i64)> = HashMap::new();
    let mut dir_counts: HashMap<String, (String, i64)> = HashMap::new();
    let mut emp_counts: HashMap<String, (String, i64)> = HashMap::new();

    for task in tasks {
        let (tkey, tlabel, _) = resolve_tool_meta(task.assigned_tool.as_deref(), tool_meta);
        tool_counts
            .entry(tkey)
            .and_modify(|(_, c)| *c += 1)
            .or_insert((tlabel, 1));

        let (ekey, elabel) = resolve_employee_meta(task.employee_id.as_deref(), emp_meta);
        emp_counts
            .entry(ekey)
            .and_modify(|(_, c)| *c += 1)
            .or_insert((elabel, 1));

        if task.tags.is_empty() {
            tag_counts
                .entry(TAG_UNTAGGED.to_string())
                .and_modify(|(_, c)| *c += 1)
                .or_insert(("未分类".to_string(), 1));
        } else {
            for tag in &task.tags {
                tag_counts
                    .entry(tag.clone())
                    .and_modify(|(_, c)| *c += 1)
                    .or_insert((tag.clone(), 1));
            }
        }

        match task
            .work_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(dir) => {
                dir_counts
                    .entry(dir.to_string())
                    .and_modify(|(_, c)| *c += 1)
                    .or_insert((work_dir_label(dir), 1));
            }
            None => {
                dir_counts
                    .entry(WORK_DIR_UNASSIGNED.to_string())
                    .and_modify(|(_, c)| *c += 1)
                    .or_insert(("未指定目录".to_string(), 1));
            }
        }
    }

    let to_sorted = |map: HashMap<String, (String, i64)>| -> Vec<FilterOption> {
        let mut list: Vec<FilterOption> = map
            .into_iter()
            .map(|(key, (label, count))| FilterOption { key, label, count })
            .collect();
        list.sort_by(|a, b| b.count.cmp(&a.count).then(a.label.cmp(&b.label)));
        list
    };

    TaskBoardOptions {
        tools: to_sorted(tool_counts),
        tags: to_sorted(tag_counts),
        work_dirs: to_sorted(dir_counts),
        employees: to_sorted(emp_counts),
    }
}

fn active_filter(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty() && *s != "all")
}

fn matches_filter(
    task: &Task,
    filter: &TaskBoardFilter,
    date_from: Option<&str>,
    date_to: Option<&str>,
) -> bool {
    if let Some(from) = date_from {
        if task.created_at.as_str() < from {
            return false;
        }
    }
    if let Some(to) = date_to {
        if task.created_at.as_str() > to {
            return false;
        }
    }
    if let Some(st) = active_filter(filter.status.as_deref()) {
        let matched = if st == "closed" {
            task.status == "done"
        } else {
            task.status == st
        };
        if !matched {
            return false;
        }
    }
    if let Some(tk) = active_filter(filter.tool_key.as_deref()) {
        let assigned = task
            .assigned_tool
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if tk == TOOL_UNASSIGNED {
            if assigned.is_some() {
                return false;
            }
        } else if assigned != Some(tk) {
            return false;
        }
    }
    if let Some(tg) = active_filter(filter.tag.as_deref()) {
        if tg == TAG_UNTAGGED {
            if !task.tags.is_empty() {
                return false;
            }
        } else if !task.tags.iter().any(|item| item == tg) {
            return false;
        }
    }
    if let Some(wd) = active_filter(filter.work_dir.as_deref()) {
        let current = task
            .work_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if wd == WORK_DIR_UNASSIGNED {
            if current.is_some() {
                return false;
            }
        } else if current != Some(wd) {
            return false;
        }
    }
    if let Some(eid) = active_filter(filter.employee_id.as_deref()) {
        let current = task
            .employee_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if eid == EMPLOYEE_UNASSIGNED {
            if current.is_some() {
                return false;
            }
        } else if current != Some(eid) {
            return false;
        }
    }
    if let Some(src) = active_filter(filter.source.as_deref()) {
        let from_chat = task
            .source_group_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        match src {
            "chat" if !from_chat => return false,
            "workbench" if from_chat => return false,
            _ => {}
        }
    }
    if let Some(prio) = filter.priority {
        if task.priority != prio {
            return false;
        }
    }
    if let Some(kw) = filter
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let lower = kw.to_lowercase();
        let hit = task.title.to_lowercase().contains(&lower)
            || task.description.to_lowercase().contains(&lower)
            || task
                .assigned_tool
                .as_deref()
                .is_some_and(|s| s.to_lowercase().contains(&lower))
            || task.tags.iter().any(|t| t.to_lowercase().contains(&lower));
        if !hit {
            return false;
        }
    }
    true
}

/// 聚合全库任务数据，生成任务看板所需的多维度统计、效率指标与明细列表。
pub fn get_task_board(
    conn: &Connection,
    filter: &TaskBoardFilter,
    tool_meta: &HashMap<String, (String, String)>,
) -> Result<TaskBoardData, String> {
    let now = Local::now().naive_local();
    let all_tasks = load_all_tasks(conn)?;
    let emp_meta: HashMap<String, String> = super::employees::list_employees(conn, false)
        .unwrap_or_default()
        .into_iter()
        .map(|e| (e.id, format!("{} (@{})", e.name, e.handle)))
        .collect();
    let options = build_options(&all_tasks, tool_meta, &emp_meta);

    let running_map: HashMap<String, bool> = all_tasks
        .iter()
        .map(|t| (t.id.clone(), t.status == "running"))
        .collect();
    let run_aggs = load_run_aggregates(conn, &running_map, now)?;
    let quota_aggs = load_quota_aggregates(conn)?;

    let date_from = normalize_date_from(filter.date_from.as_deref());
    let date_to = normalize_date_to(filter.date_to.as_deref());

    let mut rows: Vec<TaskBoardTaskRow> = Vec::new();
    let mut status_map: HashMap<String, DimAcc> = HashMap::new();
    let mut tool_map: HashMap<String, DimAcc> = HashMap::new();
    let mut tag_map: HashMap<String, DimAcc> = HashMap::new();
    let mut dir_map: HashMap<String, DimAcc> = HashMap::new();
    let mut emp_map: HashMap<String, DimAcc> = HashMap::new();
    let mut prio_map: HashMap<i64, DimAcc> = HashMap::new();

    // Daily trend buckets
    let mut daily_created: BTreeMap<String, i64> = BTreeMap::new();
    let mut daily_done: BTreeMap<String, i64> = BTreeMap::new();
    let mut daily_exec: BTreeMap<String, i64> = BTreeMap::new();
    let mut daily_runs: BTreeMap<String, i64> = BTreeMap::new();

    let mut total_tasks = 0i64;
    let mut todo_count = 0i64;
    let mut running_count = 0i64;
    let mut waiting_review_count = 0i64;
    let mut done_count = 0i64;
    let mut failed_count = 0i64;
    let mut done_first_pass = 0i64;
    let mut done_runs_sum = 0i64;
    let mut auto_run_count = 0i64;
    let mut total_runs = 0i64;
    let mut ran_task_count = 0i64;
    let mut total_exec_seconds = 0i64;
    let mut lead_sum = 0i64;
    let mut lead_count = 0i64;
    let mut total_tokens = 0i64;
    let mut total_cost_usd = 0.0f64;

    for task in &all_tasks {
        if !matches_filter(task, filter, date_from.as_deref(), date_to.as_deref()) {
            continue;
        }
        let (tkey, tlabel, tmode) = resolve_tool_meta(task.assigned_tool.as_deref(), tool_meta);
        let run_agg = run_aggs.get(&task.id);
        let run_count = run_agg.map(|r| r.run_count).unwrap_or(0);
        let exec_seconds = run_agg.map(|r| r.exec_seconds).unwrap_or(0);
        let quota_agg = quota_aggs.get(&task.id);
        let task_tokens = quota_agg.map(|q| q.tokens).unwrap_or(0);
        let task_cost = quota_agg.map(|q| q.cost_usd).unwrap_or(0.0);

        let lead_seconds = if task.status == "done" {
            let start = parse_dt(&task.created_at);
            let end = task
                .reviewed_at
                .as_deref()
                .and_then(parse_dt)
                .or_else(|| parse_dt(&task.updated_at));
            match (start, end) {
                (Some(s), Some(e)) => Some((e - s).num_seconds().max(0)),
                _ => None,
            }
        } else {
            None
        };

        let (ekey, elabel) = resolve_employee_meta(task.employee_id.as_deref(), &emp_meta);
        let row = TaskBoardTaskRow {
            id: task.id.clone(),
            title: task.title.clone(),
            status: task.status.clone(),
            priority: task.priority,
            assigned_tool: task.assigned_tool.clone(),
            tool_name: tlabel.clone(),
            tags: task.tags.clone(),
            work_dir: task.work_dir.clone(),
            auto_run: task.auto_run,
            retry_count: task.retry_count,
            run_count,
            exec_seconds,
            lead_seconds,
            total_tokens: task_tokens,
            cost_usd: task_cost,
            created_at: task.created_at.clone(),
            updated_at: task.updated_at.clone(),
            reviewed_at: task.reviewed_at.clone(),
            employee_id: task.employee_id.clone(),
            employee_name: task.employee_id.as_deref().map(|_| elabel.clone()),
            source_group_id: task.source_group_id.clone(),
        };

        total_tasks += 1;
        match row.status.as_str() {
            "todo" => todo_count += 1,
            "running" => running_count += 1,
            "waiting_review" => waiting_review_count += 1,
            "done" => {
                done_count += 1;
                if row.retry_count == 0 {
                    done_first_pass += 1;
                }
                done_runs_sum += row.run_count;
            }
            "failed" => failed_count += 1,
            _ => {}
        }
        if row.auto_run {
            auto_run_count += 1;
        }
        total_runs += row.run_count;
        if row.run_count > 0 {
            ran_task_count += 1;
        }
        total_exec_seconds += row.exec_seconds;
        if let Some(lead) = row.lead_seconds {
            lead_sum += lead;
            lead_count += 1;
        }
        total_tokens += row.total_tokens;
        total_cost_usd += row.cost_usd;

        // Status dimension
        status_map
            .entry(row.status.clone())
            .or_insert_with(|| DimAcc {
                label: status_label(&row.status).to_string(),
                ..Default::default()
            })
            .add_task(&row);

        // Tool dimension
        tool_map
            .entry(tkey)
            .or_insert_with(|| DimAcc {
                label: tlabel,
                mode: tmode,
                ..Default::default()
            })
            .add_task(&row);

        // Employee dimension
        emp_map
            .entry(ekey)
            .or_insert_with(|| DimAcc {
                label: elabel,
                ..Default::default()
            })
            .add_task(&row);

        // Tag dimension
        if row.tags.is_empty() {
            tag_map
                .entry(TAG_UNTAGGED.to_string())
                .or_insert_with(|| DimAcc {
                    label: "未分类".to_string(),
                    ..Default::default()
                })
                .add_task(&row);
        } else {
            for tag in &row.tags {
                tag_map
                    .entry(tag.clone())
                    .or_insert_with(|| DimAcc {
                        label: tag.clone(),
                        ..Default::default()
                    })
                    .add_task(&row);
            }
        }

        // Work dir dimension
        match row
            .work_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(dir) => {
                dir_map
                    .entry(dir.to_string())
                    .or_insert_with(|| DimAcc {
                        label: work_dir_label(dir),
                        ..Default::default()
                    })
                    .add_task(&row);
            }
            None => {
                dir_map
                    .entry(WORK_DIR_UNASSIGNED.to_string())
                    .or_insert_with(|| DimAcc {
                        label: "未指定目录".to_string(),
                        ..Default::default()
                    })
                    .add_task(&row);
            }
        }

        // Priority dimension
        prio_map
            .entry(row.priority)
            .or_insert_with(|| DimAcc {
                label: priority_label(row.priority).to_string(),
                ..Default::default()
            })
            .add_task(&row);

        // Daily trend
        if let Some(created_day) = parse_date_prefix(&row.created_at) {
            *daily_created
                .entry(created_day.format("%Y-%m-%d").to_string())
                .or_insert(0) += 1;
        }
        if row.status == "done" {
            let done_day = row
                .reviewed_at
                .as_deref()
                .and_then(parse_date_prefix)
                .or_else(|| parse_date_prefix(&row.updated_at));
            if let Some(day) = done_day {
                *daily_done
                    .entry(day.format("%Y-%m-%d").to_string())
                    .or_insert(0) += 1;
            }
        }
        if let Some(agg) = run_agg {
            for (day, secs) in &agg.daily_exec {
                *daily_exec.entry(day.clone()).or_insert(0) += *secs;
                *daily_runs.entry(day.clone()).or_insert(0) += 1;
            }
        }

        rows.push(row);
    }

    // Build ordered status list
    let by_status: Vec<DimensionStat> = ["done", "waiting_review", "running", "todo", "failed"]
        .into_iter()
        .map(|st| {
            status_map
                .remove(st)
                .unwrap_or_else(|| DimAcc {
                    label: status_label(st).to_string(),
                    ..Default::default()
                })
                .into_dimension(st.to_string())
        })
        .collect();

    // Build ordered tool list
    let mut by_tool: Vec<ToolDimensionStat> = tool_map
        .into_iter()
        .map(|(k, acc)| acc.into_tool_dimension(k))
        .collect();
    by_tool.sort_by(|a, b| {
        b.task_count
            .cmp(&a.task_count)
            .then(b.total_exec_seconds.cmp(&a.total_exec_seconds))
            .then(a.label.cmp(&b.label))
    });

    // Build ordered tag list
    let mut by_tag: Vec<DimensionStat> = tag_map
        .into_iter()
        .map(|(k, acc)| acc.into_dimension(k))
        .collect();
    by_tag.sort_by(|a, b| {
        b.task_count
            .cmp(&a.task_count)
            .then(b.total_exec_seconds.cmp(&a.total_exec_seconds))
            .then(a.label.cmp(&b.label))
    });

    // Build ordered work dir list
    let mut by_work_dir: Vec<DimensionStat> = dir_map
        .into_iter()
        .map(|(k, acc)| acc.into_dimension(k))
        .collect();
    by_work_dir.sort_by(|a, b| {
        b.task_count
            .cmp(&a.task_count)
            .then(b.total_exec_seconds.cmp(&a.total_exec_seconds))
            .then(a.label.cmp(&b.label))
    });

    // Build ordered employee list
    let mut by_employee: Vec<DimensionStat> = emp_map
        .into_iter()
        .map(|(k, acc)| acc.into_dimension(k))
        .collect();
    by_employee.sort_by(|a, b| {
        b.task_count
            .cmp(&a.task_count)
            .then(b.total_exec_seconds.cmp(&a.total_exec_seconds))
            .then(a.label.cmp(&b.label))
    });

    // Build ordered priority list (Urgent -> High -> Normal)
    let by_priority: Vec<DimensionStat> = [2i64, 1, 0]
        .into_iter()
        .map(|p| {
            prio_map
                .remove(&p)
                .unwrap_or_else(|| DimAcc {
                    label: priority_label(p).to_string(),
                    ..Default::default()
                })
                .into_dimension(p.to_string())
        })
        .collect();

    // Build continuous daily trend series (up to 60 days so charts remain crisp)
    let today = now.date();
    let trend_end = filter
        .date_to
        .as_deref()
        .and_then(parse_date_prefix)
        .unwrap_or(today);
    let trend_start = filter
        .date_from
        .as_deref()
        .and_then(parse_date_prefix)
        .unwrap_or_else(|| trend_end - Duration::days(13));
    let clamped_start = if (trend_end - trend_start).num_days() > 59 {
        trend_end - Duration::days(59)
    } else if trend_start > trend_end {
        trend_end
    } else {
        trend_start
    };
    let mut daily_trend = Vec::new();
    let mut cursor = clamped_start;
    while cursor <= trend_end {
        let key = cursor.format("%Y-%m-%d").to_string();
        daily_trend.push(DailyTrendPoint {
            created_count: *daily_created.get(&key).unwrap_or(&0),
            done_count: *daily_done.get(&key).unwrap_or(&0),
            exec_seconds: *daily_exec.get(&key).unwrap_or(&0),
            run_count: *daily_runs.get(&key).unwrap_or(&0),
            date: key,
        });
        cursor += Duration::days(1);
    }

    let summary = TaskBoardSummary {
        total_tasks,
        todo_count,
        running_count,
        waiting_review_count,
        done_count,
        failed_count,
        completion_rate: if total_tasks > 0 {
            done_count as f64 / total_tasks as f64
        } else {
            0.0
        },
        first_pass_rate: if done_count > 0 {
            done_first_pass as f64 / done_count as f64
        } else {
            0.0
        },
        auto_run_ratio: if total_tasks > 0 {
            auto_run_count as f64 / total_tasks as f64
        } else {
            0.0
        },
        total_runs,
        total_exec_seconds,
        avg_exec_seconds: if ran_task_count > 0 {
            total_exec_seconds / ran_task_count
        } else {
            0
        },
        avg_lead_seconds: if lead_count > 0 {
            Some(lead_sum / lead_count)
        } else {
            None
        },
        avg_runs_per_done: if done_count > 0 {
            done_runs_sum as f64 / done_count as f64
        } else {
            0.0
        },
        total_tokens,
        total_cost_usd,
    };

    Ok(TaskBoardData {
        summary,
        by_status,
        by_tool,
        by_tag,
        by_work_dir,
        by_employee,
        by_priority,
        daily_trend,
        tasks: rows,
        options,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use rusqlite::params;

    fn seed_board_db() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("board.db")).unwrap();

        // Task 1: done, codex_cli, tags ["后端", "性能"], priority 2, 2 runs (120s + 60s = 180s), lead 1h (3600s)
        conn.execute(
            "INSERT INTO tasks (id, title, description, status, assigned_tool, auto_run, tags, work_dir, priority, retry_count, created_at, updated_at, reviewed_at)
             VALUES ('t1', '优化 SQL 查询', '慢查询治理', 'done', 'codex_cli', 1, '[\"后端\",\"性能\"]', '/proj/erp', 2, 0, '2026-12-01 10:00:00', '2026-12-01 11:00:00', '2026-12-01 11:00:00')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs (task_id, tool_key, mode, exit_code, started_at, finished_at)
             VALUES ('t1', 'codex_cli', 'cli', 0, '2026-12-01 10:05:00', '2026-12-01 10:07:00'),
                    ('t1', 'codex_cli', 'cli', 0, '2026-12-01 10:10:00', '2026-12-01 10:11:00')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO quota_logs (tool_key, task_id, input_tokens, output_tokens, estimated_cost_usd, request_count, usage_source, recorded_at)
             VALUES ('codex_cli', 't1', 1000, 500, 0.12, 1, 'json', '2026-12-01 10:11:00')",
            [],
        )
        .unwrap();

        // Task 2: done with 1 retry, claude_cli, tags ["前端"], priority 1, 1 run (300s), lead 2h (7200s)
        conn.execute(
            "INSERT INTO tasks (id, title, description, status, assigned_tool, auto_run, tags, work_dir, priority, retry_count, created_at, updated_at, reviewed_at)
             VALUES ('t2', '重构看板页面', 'UI 视觉升级', 'done', 'claude_cli', 0, '[\"前端\"]', '/proj/web', 1, 1, '2026-12-02 09:00:00', '2026-12-02 11:00:00', '2026-12-02 11:00:00')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs (task_id, tool_key, mode, exit_code, started_at, finished_at)
             VALUES ('t2', 'claude_cli', 'cli', 0, '2026-12-02 09:30:00', '2026-12-02 09:35:00')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO quota_logs (tool_key, task_id, input_tokens, output_tokens, estimated_cost_usd, request_count, usage_source, recorded_at)
             VALUES ('claude_cli', 't2', 2000, 1500, 0.45, 1, 'json', '2026-12-02 09:35:00')",
            [],
        )
        .unwrap();

        // Task 3: failed, codex_cli, untagged, no work_dir, priority 0, 1 run (60s)
        conn.execute(
            "INSERT INTO tasks (id, title, description, status, assigned_tool, auto_run, tags, work_dir, priority, retry_count, created_at, updated_at)
             VALUES ('t3', '修复打包脚本', '构建异常', 'failed', 'codex_cli', 1, '[]', NULL, 0, 2, '2026-12-03 14:00:00', '2026-12-03 14:10:00')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs (task_id, tool_key, mode, exit_code, started_at, finished_at)
             VALUES ('t3', 'codex_cli', 'cli', 1, '2026-12-03 14:01:00', '2026-12-03 14:02:00')",
            [],
        )
        .unwrap();

        // Task 4: todo, unassigned, no runs
        conn.execute(
            "INSERT INTO tasks (id, title, description, status, assigned_tool, auto_run, tags, work_dir, priority, retry_count, created_at, updated_at)
             VALUES ('t4', '调研新模型', '', 'todo', NULL, 0, '[\"调研\"]', '/proj/erp', 0, 0, '2026-12-04 08:00:00', '2026-12-04 08:00:00')",
            params![],
        )
        .unwrap();

        (dir, conn)
    }

    #[test]
    fn aggregates_full_board_accurately() {
        let (_dir, conn) = seed_board_db();
        let mut meta = HashMap::new();
        meta.insert(
            "codex_cli".to_string(),
            ("Codex CLI".to_string(), "cli".to_string()),
        );
        meta.insert(
            "claude_cli".to_string(),
            ("Claude Code".to_string(), "cli".to_string()),
        );

        let board = get_task_board(&conn, &TaskBoardFilter::default(), &meta).unwrap();
        assert_eq!(board.summary.total_tasks, 4);
        assert_eq!(board.summary.done_count, 2);
        assert_eq!(board.summary.failed_count, 1);
        assert_eq!(board.summary.todo_count, 1);
        assert!((board.summary.completion_rate - 0.5).abs() < 1e-6);
        assert!((board.summary.first_pass_rate - 0.5).abs() < 1e-6);
        assert_eq!(board.summary.total_runs, 4);
        assert_eq!(board.summary.total_exec_seconds, 180 + 300 + 60);
        // 3 tasks actually ran (t1, t2, t3); t4 has 0 runs so avg = 540 / 3 = 180
        assert_eq!(board.summary.avg_exec_seconds, 180);
        // Done tasks lead time: (3600 + 7200) / 2 = 5400
        assert_eq!(board.summary.avg_lead_seconds, Some(5400));
        assert_eq!(board.summary.total_tokens, 5000);
        assert!((board.summary.total_cost_usd - 0.57).abs() < 1e-6);

        // Tool breakdown
        let codex = board
            .by_tool
            .iter()
            .find(|t| t.key == "codex_cli")
            .expect("应包含 codex_cli");
        assert_eq!(codex.label, "Codex CLI");
        assert_eq!(codex.task_count, 2);
        assert_eq!(codex.done_count, 1);
        assert_eq!(codex.failed_count, 1);
        assert_eq!(codex.total_exec_seconds, 240);
        assert_eq!(codex.total_tokens, 1500);

        // WorkDir breakdown
        let erp = board
            .by_work_dir
            .iter()
            .find(|d| d.key == "/proj/erp")
            .expect("应包含 /proj/erp");
        assert_eq!(erp.label, "erp");
        assert_eq!(erp.task_count, 2);
    }

    #[test]
    fn filters_by_date_tool_tag_and_preserves_full_options() {
        let (_dir, conn) = seed_board_db();
        let meta = HashMap::new();

        let filter = TaskBoardFilter {
            date_from: Some("2026-12-01".to_string()),
            date_to: Some("2026-12-02".to_string()),
            tool_key: Some("codex_cli".to_string()),
            tag: Some("后端".to_string()),
            ..Default::default()
        };
        let board = get_task_board(&conn, &filter, &meta).unwrap();
        assert_eq!(board.summary.total_tasks, 1);
        assert_eq!(board.tasks[0].id, "t1");
        assert_eq!(board.daily_trend.len(), 2);
        assert_eq!(board.daily_trend[0].created_count, 1);
        assert_eq!(board.daily_trend[0].done_count, 1);
        assert_eq!(board.daily_trend[0].exec_seconds, 180);

        // Filter options still reflect all 4 tasks so dropdowns remain usable
        assert_eq!(board.options.tools.len(), 3);
        assert!(board.options.tags.iter().any(|t| t.key == TAG_UNTAGGED));
    }

    #[test]
    fn aggregates_by_employee_and_filters_by_source_group() {
        let (_dir, conn) = seed_board_db();
        let emps = db::seed_default_employees(&conn, true).unwrap();
        let jase = emps.iter().find(|e| e.handle == "Jase").unwrap();

        conn.execute(
            "INSERT INTO tasks (id, title, description, status, assigned_tool, auto_run, tags, work_dir, priority, retry_count, employee_id, source_group_id, created_at, updated_at)
             VALUES ('t_chat', '群聊派发任务', '', 'done', 'codex_cli', 0, '[]', '/proj/erp', 1, 0, ?1, 'group-1', '2026-12-05 10:00:00', '2026-12-05 10:10:00')",
            params![jase.id],
        )
        .unwrap();

        let meta = HashMap::new();
        let all = get_task_board(&conn, &TaskBoardFilter::default(), &meta).unwrap();
        assert_eq!(all.summary.total_tasks, 5);
        assert!(all
            .by_employee
            .iter()
            .any(|e| e.key == jase.id && e.task_count == 1));
        assert!(all
            .by_employee
            .iter()
            .any(|e| e.key == EMPLOYEE_UNASSIGNED && e.task_count == 4));

        let chat_only = get_task_board(
            &conn,
            &TaskBoardFilter {
                source: Some("chat".to_string()),
                ..Default::default()
            },
            &meta,
        )
        .unwrap();
        assert_eq!(chat_only.summary.total_tasks, 1);
        assert_eq!(chat_only.tasks[0].id, "t_chat");

        let workbench_only = get_task_board(
            &conn,
            &TaskBoardFilter {
                source: Some("workbench".to_string()),
                ..Default::default()
            },
            &meta,
        )
        .unwrap();
        assert_eq!(workbench_only.summary.total_tasks, 4);

        let by_emp = get_task_board(
            &conn,
            &TaskBoardFilter {
                employee_id: Some(jase.id.clone()),
                ..Default::default()
            },
            &meta,
        )
        .unwrap();
        assert_eq!(by_emp.summary.total_tasks, 1);
        assert_eq!(by_emp.tasks[0].id, "t_chat");
    }
}
