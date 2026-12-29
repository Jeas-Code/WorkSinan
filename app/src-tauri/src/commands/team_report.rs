use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::AppState;

const PAGE_SIZE: usize = 50;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportFilter {
    from: Option<String>,
    to: Option<String>,
    project_id: Option<String>,
    employee_id: Option<String>,
    page: Option<usize>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    entries: i64,
    tokens: i64,
    cost_usd: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Execution {
    run_id: i64,
    task_id: String,
    title: Option<String>,
    employee_id: Option<String>,
    employee: Option<String>,
    role: Option<String>,
    project_id: Option<String>,
    project: Option<String>,
    tool: Option<String>,
    started: Option<String>,
    finished: Option<String>,
    exit_code: Option<i64>,
    seconds: Option<i64>,
    usage: Usage,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    tasks: usize,
    runs: usize,
    normal: usize,
    failed: usize,
    open: usize,
    seconds: i64,
    missing_usage: usize,
    usage: Usage,
    #[serde(skip)]
    task_ids: HashSet<String>,
}

impl Counts {
    fn add(&mut self, row: &Execution) {
        if self.task_ids.insert(row.task_id.clone()) {
            self.tasks += 1;
        }
        self.runs += 1;
        match row.exit_code {
            None => self.open += 1,
            Some(0) => self.normal += 1,
            _ => self.failed += 1,
        }
        self.seconds = self.seconds.saturating_add(row.seconds.unwrap_or(0));
        self.usage.entries += row.usage.entries;
        self.usage.tokens = self.usage.tokens.saturating_add(row.usage.tokens);
        self.usage.cost_usd += row.usage.cost_usd;
        self.missing_usage += usize::from(row.usage.entries == 0);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmployeeReport {
    employee_id: Option<String>,
    employee: Option<String>,
    role: Option<String>,
    counts: Counts,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamReport {
    total: Counts,
    employees: Vec<EmployeeReport>,
    rows: Vec<Execution>,
    page_size: usize,
    unattributed: Option<Usage>,
}

fn sql_error(e: rusqlite::Error) -> String {
    format!("读取执行汇报失败: {e}")
}

fn date_filter(day: Option<&str>) -> Result<Option<String>, String> {
    day.filter(|d| !d.is_empty())
        .map(|d| {
            NaiveDate::parse_from_str(d, "%Y-%m-%d")
                .map(|value| value.format("%Y-%m-%d").to_string())
                .map_err(|_| "日期格式不正确".to_owned())
        })
        .transpose()
}

// Never infer ownership from the current task assignment. Old rows retain NULL snapshots.
// Aggregate by run before joining so several quota lines do not multiply run or task counts.
const RUNS: &str = "
    WITH usage AS (
        SELECT run_id, task_id, COUNT(*) entries,
            SUM(COALESCE(input_tokens,0) + COALESCE(output_tokens,0)) tokens,
            SUM(COALESCE(estimated_cost_usd,0.0)) cost
        FROM quota_logs WHERE run_id IS NOT NULL GROUP BY run_id, task_id
    )
    SELECT r.id, r.task_id, r.task_title_snapshot, r.employee_snapshot, r.employee_name_snapshot,
           r.role_snapshot, r.project_snapshot, r.project_name_snapshot, r.tool_key, r.started_at,
           r.finished_at, r.exit_code,
           max(0,unixepoch(r.finished_at)-unixepoch(r.started_at)),
           COALESCE(q.entries,0), COALESCE(q.tokens,0), COALESCE(q.cost,0.0)
    FROM task_runs r LEFT JOIN usage q ON q.run_id=r.id AND q.task_id=r.task_id
    WHERE (?1 IS NULL OR substr(r.started_at,1,10)>=?1)
      AND (?2 IS NULL OR substr(r.started_at,1,10)<=?2)
      AND (?3 IS NULL OR COALESCE(r.project_snapshot,'')=?3)
      AND (?4 IS NULL OR COALESCE(r.employee_snapshot,'')=?4)
    ORDER BY r.started_at DESC, r.id DESC";

fn report(conn: &Connection, filter: ReportFilter) -> Result<TeamReport, String> {
    let from = date_filter(filter.from.as_deref())?;
    let to = date_filter(filter.to.as_deref())?;
    if matches!((&from,&to), (Some(a),Some(b)) if a>b) {
        return Err("开始日期不能晚于结束日期".into());
    }
    let offset = filter.page.unwrap_or(0).saturating_mul(PAGE_SIZE);
    let mut query = conn.prepare(RUNS).map_err(sql_error)?;
    let runs = query
        .query_map(
            params![from, to, filter.project_id, filter.employee_id],
            |r| {
                Ok(Execution {
                    run_id: r.get(0)?,
                    task_id: r.get(1)?,
                    title: r.get(2)?,
                    employee_id: r.get(3)?,
                    employee: r.get(4)?,
                    role: r.get(5)?,
                    project_id: r.get(6)?,
                    project: r.get(7)?,
                    tool: r.get(8)?,
                    started: r.get(9)?,
                    finished: r.get(10)?,
                    exit_code: r.get(11)?,
                    seconds: r.get(12)?,
                    usage: Usage {
                        entries: r.get(13)?,
                        tokens: r.get(14)?,
                        cost_usd: r.get(15)?,
                    },
                })
            },
        )
        .map_err(sql_error)?;
    let mut rows = Vec::with_capacity(PAGE_SIZE);
    let mut total = Counts::default();
    let mut groups = BTreeMap::new();
    for result in runs {
        let run = result.map_err(sql_error)?;
        let key = (
            run.employee_id.clone(),
            run.employee.clone(),
            run.role.clone(),
        );
        groups.entry(key).or_insert_with(Counts::default).add(&run);
        let visible = total.runs >= offset && rows.len() < PAGE_SIZE;
        total.add(&run);
        if visible {
            rows.push(run);
        }
    }
    let mut employees: Vec<_> = groups
        .into_iter()
        .map(|((employee_id, employee, role), counts)| EmployeeReport {
            employee_id,
            employee,
            role,
            counts,
        })
        .collect();
    employees.sort_by(|a, b| {
        b.counts
            .runs
            .cmp(&a.counts.runs)
            .then(a.employee.cmp(&b.employee))
    });
    // A task may be retried under a new project or employee. Do not prorate legacy charges.
    let unattributed = if filter.project_id.is_none() && filter.employee_id.is_none() {
        Some(conn.query_row(
           "SELECT COUNT(*), COALESCE(SUM(COALESCE(input_tokens,0)+COALESCE(output_tokens,0)),0),
               COALESCE(SUM(estimated_cost_usd),0.0)
            FROM quota_logs q
            WHERE q.task_id IS NOT NULL AND q.task_id<>''
              AND NOT EXISTS(SELECT 1 FROM task_runs r WHERE r.id=q.run_id AND r.task_id=q.task_id)
              AND (?1 IS NULL OR substr(q.recorded_at,1,10)>=?1)
              AND (?2 IS NULL OR substr(q.recorded_at,1,10)<=?2)",
            params![from,to],
            |r|Ok(Usage{entries:r.get(0)?,tokens:r.get(1)?,cost_usd:r.get(2)?})
        ).map_err(sql_error)?)
    } else {
        None
    };
    Ok(TeamReport {
        total,
        employees,
        rows,
        page_size: PAGE_SIZE,
        unattributed,
    })
}

#[tauri::command]
pub fn team_report(state: State<'_, AppState>, filter: ReportFilter) -> Result<TeamReport, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_owned())?;
    report(&conn, filter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn sample() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("report.db")).unwrap();
        conn.execute_batch("
            INSERT INTO projects(id,name) VALUES('p1','财务'),('p2','研发');
            INSERT INTO digital_employees(id,name,handle,role,created_at,updated_at)
                VALUES('e','张三','san','会计','2026-03-01','2026-03-01');
            INSERT INTO tasks(id,title,status,employee_id,project_id) VALUES('t','月报','todo','e','p1');
            INSERT INTO task_runs(task_id,tool_key,exit_code,started_at,finished_at)
                VALUES('t','cli',0,'2026-03-01 23:59:58','2026-03-02 00:00:03');
            UPDATE digital_employees SET name='张工',role='数据分析' WHERE id='e';
            UPDATE tasks SET project_id='p2',title='第二次月报' WHERE id='t';
            INSERT INTO task_runs(task_id,tool_key,exit_code,started_at,finished_at)
                VALUES('t','cli',1,'2026-03-02 00:04:00','2026-03-02 00:06:00');
            INSERT INTO task_runs(task_id,tool_key,started_at)
                VALUES('t','cli','2026-03-02 00:07:00');
            UPDATE task_runs SET employee_snapshot=NULL,role_snapshot=NULL,employee_name_snapshot=NULL,
                project_snapshot=NULL,project_name_snapshot=NULL,task_title_snapshot=NULL WHERE id=3;
        ").unwrap();
        for (run, amount) in [(Some(1), 0.5), (Some(1), 0.25), (Some(2), 2.0), (None, 7.0)] {
            db::add_run_quota_log(&conn, run, "cli", Some("t"), 10, 5, amount, 1, "json").unwrap();
        }
        (dir, conn)
    }

    #[test]
    fn separates_project_role_and_legacy_costs() {
        let (_temp, conn) = sample();
        let r = report(&conn, ReportFilter::default()).unwrap();
        assert_eq!(r.total.tasks, 1);
        assert_eq!(r.total.runs, 3);
        assert_eq!(r.total.seconds, 125);
        assert_eq!(r.total.usage.cost_usd, 2.75);
        assert_eq!(r.total.usage.tokens, 45);
        assert_eq!(r.total.missing_usage, 1);
        assert_eq!(r.unattributed.unwrap().cost_usd, 7.0);
        assert_eq!(r.employees.len(), 3);
        assert_eq!(r.rows[2].role.as_deref(), Some("会计"));
        assert_eq!(r.rows[2].employee.as_deref(), Some("张三"));
        assert_eq!(r.rows[2].project.as_deref(), Some("财务"));
        assert_eq!(r.rows[2].title.as_deref(), Some("月报"));
        assert_eq!(r.rows[1].employee.as_deref(), Some("张工"));
        assert!(r.rows[0].employee_id.is_none());
    }

    #[test]
    fn filters_by_start_day_and_snapshot_only() {
        let (_temp, conn) = sample();
        let f = ReportFilter {
            from: Some("2026-03-01".into()),
            to: Some("2026-03-01".into()),
            project_id: Some("p1".into()),
            ..Default::default()
        };
        let r = report(&conn, f).unwrap();
        assert_eq!(r.total.runs, 1);
        assert_eq!(r.total.usage.cost_usd, 0.75);
        assert!(r.unattributed.is_none());
        let r = report(
            &conn,
            ReportFilter {
                employee_id: Some(String::new()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(r.total.runs, 1);
        assert!(r.rows[0].title.is_none());
        assert!(report(
            &conn,
            ReportFilter {
                from: Some("2026-02-30".into()),
                ..Default::default()
            }
        )
        .is_err());
    }

    #[test]
    fn paging_preserves_full_summary() {
        let (_temp, conn) = sample();
        for _ in 0..PAGE_SIZE {
            db::insert_run(&conn, "t", "cli", "cli", "").unwrap();
        }
        let page = report(
            &conn,
            ReportFilter {
                page: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(page.total.runs, PAGE_SIZE + 3);
        assert_eq!(page.rows.len(), 3);
        assert_eq!(page.total.tasks, 1);
    }
}
