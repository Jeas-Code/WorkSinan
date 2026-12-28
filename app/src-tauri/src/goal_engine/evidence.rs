use super::*;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs, path::Path};

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub milestone_id: String,
    pub kind: String,
    pub title: String,
    pub filename: String,
    pub start_day: NaiveDate,
    pub end_day: Option<NaiveDate>,
    pub target: Option<f64>,
    pub unit: Option<String>,
}

fn validate_rule(
    c: &Connection,
    gid: &str,
    s: &Rule,
    exclude_id: Option<&str>,
) -> Result<(), String> {
    if !db::get_goal_milestone(c, &s.milestone_id)?.is_some_and(|m| m.goal_id == gid) {
        return Err("请选择本目标的里程碑".into());
    }
    if !matches!(s.kind.as_str(), "delivery" | "metric" | "operation")
        || s.title.trim().is_empty()
        || s.end_day.is_some_and(|d| d < s.start_day)
    {
        return Err("请检查类型、标题及起止日期".into());
    }
    if s.filename.trim().is_empty()
        || s.filename.contains(['/', '\\', ':'])
        || s.filename.starts_with('.')
        || matches!(
            s.filename.to_lowercase().as_str(),
            "run.log" | "agents.md" | "claude.md" | "context.md" | "chat_context.md"
        )
    {
        return Err("请指定产物目录下的交付文件名".into());
    }
    if s.kind == "metric"
        && (s.target.is_none()
            || s.end_day.is_none()
            || s.unit.as_deref().is_none_or(|u| u.trim().is_empty()))
    {
        return Err("指标需要目标下限、单位和观察截止日".into());
    }
    for (id, prior) in rules(c, gid)? {
        if exclude_id.is_some_and(|skip| skip == id) {
            continue;
        }
        if prior.milestone_id == s.milestone_id
            && (prior.filename == s.filename
                || (prior.kind == "operation") != (s.kind == "operation"))
        {
            return Err("同阶段文件名须唯一，每日运营请使用单独阶段".into());
        }
    }
    Ok(())
}

fn has_objective_records(c: &Connection, oid: &str) -> Result<bool, String> {
    let has_evidence: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM goal_evidence WHERE objective_id=?1)",
            [oid],
            |r| r.get(0),
        )
        .map_err(sql)?;
    if has_evidence {
        return Ok(true);
    }
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM operation_periods WHERE objective_id=?1)",
        [oid],
        |r| r.get(0),
    )
    .map_err(sql)
}

pub fn configure(c: &Connection, gid: &str, s: &Rule) -> Result<String, String> {
    let g = policy::active(c, gid)?;
    if !matches!(g.planning_phase.as_str(), "planning" | "awaiting_approval") {
        return Err("请先退回计划，再修改验收约定".into());
    }
    validate_rule(c, gid, s, None)?;
    let id = uuid::Uuid::new_v4().to_string();
    c.execute(
        "INSERT INTO goal_objectives VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            id,
            gid,
            s.kind,
            s.title,
            json!(s).to_string(),
            s.start_day.to_string(),
            s.end_day.map(|d| d.to_string()),
            db::now_string()
        ],
    )
    .map_err(sql)?;
    Ok(id)
}

pub fn update(c: &Connection, gid: &str, oid: &str, s: &Rule) -> Result<(), String> {
    let g = policy::active(c, gid)?;
    if !matches!(g.planning_phase.as_str(), "planning" | "awaiting_approval") {
        return Err("请先退回计划，再修改验收约定".into());
    }
    let (_, existing) = rules(c, gid)?
        .into_iter()
        .find(|(id, _)| id == oid)
        .ok_or("验收项不存在")?;
    if has_objective_records(c, oid)?
        && (existing.kind != s.kind
            || existing.milestone_id != s.milestone_id
            || existing.filename != s.filename)
    {
        return Err("该验收项已有提交证据或运营记录，不可变更类型、关联阶段或文件名".into());
    }
    validate_rule(c, gid, s, Some(oid))?;
    let affected = c
        .execute(
            "UPDATE goal_objectives SET kind=?1, title=?2, rule=?3, start_day=?4, end_day=?5 WHERE id=?6 AND goal_id=?7",
            params![
                s.kind,
                s.title,
                json!(s).to_string(),
                s.start_day.to_string(),
                s.end_day.map(|d| d.to_string()),
                oid,
                gid
            ],
        )
        .map_err(sql)?;
    if affected != 1 {
        return Err("验收项不存在".into());
    }
    Ok(())
}

pub fn remove(c: &Connection, gid: &str, oid: &str) -> Result<(), String> {
    let g = policy::active(c, gid)?;
    if !matches!(g.planning_phase.as_str(), "planning" | "awaiting_approval") {
        return Err("请先退回计划，再修改验收约定".into());
    }
    if !rules(c, gid)?.iter().any(|(id, _)| id == oid) {
        return Err("验收项不存在".into());
    }
    if has_objective_records(c, oid)? {
        return Err("该验收项已有提交证据或运营记录，无法直接删除".into());
    }
    c.execute(
        "DELETE FROM goal_objectives WHERE id=?1 AND goal_id=?2",
        params![oid, gid],
    )
    .map_err(sql)?;
    Ok(())
}

pub fn rules(c: &Connection, gid: &str) -> Result<Vec<(String, Rule)>, String> {
    let mut stmt = c
        .prepare("SELECT id,rule FROM goal_objectives WHERE goal_id=?1 ORDER BY rowid")
        .map_err(sql)?;
    let rows = stmt
        .query_map([gid], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(sql)?;
    rows.map(|r| {
        let (id, s) = r.map_err(sql)?;
        Ok((id, serde_json::from_str(&s).map_err(|e| e.to_string())?))
    })
    .collect()
}

fn metric(bytes: &[u8], s: &Rule) -> Result<(NaiveDate, f64), String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|_| "指标证据应为 JSON 文件")?;
    let day: NaiveDate = v["day"]
        .as_str()
        .ok_or("缺少业务日")?
        .parse()
        .map_err(|_| "日期格式应为 YYYY-MM-DD")?;
    if day < s.start_day
        || day > s.end_day.ok_or("缺少截止日")?
        || day > chrono::Local::now().date_naive()
        || v["unit"].as_str() != s.unit.as_deref()
        || v["source"].as_str().is_none_or(|p| p.trim().is_empty())
        || v["complete"].as_bool() != Some(true)
    {
        return Err("指标范围、来源、单位或样本完整性不符合约定".into());
    }
    let n = v["numerator"].as_f64().ok_or("缺少分子")?;
    let d = v["denominator"].as_f64().ok_or("缺少分母")?;
    if d <= 0. || !(n / d).is_finite() {
        return Err("分母必须为正值且结果有效".into());
    }
    Ok((day, n / d))
}

pub fn submit(c: &Connection, root: &Path, args: &Value, is_metric: bool) -> Result<Value, String> {
    let field = |k: &str| {
        args[k]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("缺少 {k}"))
    };
    let gid = field("goal_id")?;
    let oid = field("objective_id")?;
    let task = field("task_id")?;
    let key = field("request_id")?;
    let note = field("note")?;
    let t = db::get_task(c, task)?.ok_or("任务不存在")?;
    let (_, s) = rules(c, gid)?
        .into_iter()
        .find(|(id, _)| id == oid)
        .ok_or("目标与验收项不匹配")?;
    if t.goal_id.as_deref() != Some(gid)
        || t.milestone_id.as_ref() != Some(&s.milestone_id)
        || is_metric != (s.kind == "metric")
        || t.tags.iter().any(|x| x == "milestone-review")
    {
        return Err("证据与任务、阶段或类型不符".into());
    }
    let out = crate::runner::output_dir_for(root, task);
    let src = out.join(&s.filename);
    if !fs::symlink_metadata(&src)
        .is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() <= 50 * 1024 * 1024)
        || !src.canonicalize().is_ok_and(|p| {
            root.canonicalize()
                .is_ok_and(|r| p.starts_with(r.join("outputs").join(task)))
        })
    {
        return Err("证据需为本任务产物目录中的非空普通文件，最大 50 MB".into());
    }
    let bytes = fs::read(&src).map_err(|e| e.to_string())?;
    let tx = c.unchecked_transaction().map_err(sql)?;
    use rusqlite::OptionalExtension;
    let old:Option<(String,String,String,String)>=c.query_row("SELECT id,task_id,snapshot_path,note FROM goal_evidence WHERE objective_id=?1 AND request_id=?2",params![oid,key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(sql)?;
    if let Some((id, old_task, path, old_note)) = old {
        if old_task == task && old_note == note && fs::read(path).is_ok_and(|b| b == bytes) {
            return Ok(json!({"evidenceId":id}));
        }
        return Err("请求编号已用于其他证据版本".into());
    }
    let g = policy::active(c, gid)?;
    if !matches!(g.planning_phase.as_str(), "executing" | "verifying")
        || !matches!(t.status.as_str(), "running" | "waiting_review" | "done")
    {
        return Err("当前阶段不接受新证据".into());
    }
    if s.kind=="operation" && !c.query_row("SELECT EXISTS(SELECT 1 FROM operation_periods WHERE objective_id=?1 AND task_id=?2)",params![oid,task],|r|r.get::<_,bool>(0)).map_err(sql)?{return Err("不是本期履职任务".into())}
    let observation = if is_metric {
        Some(metric(&bytes, &s)?)
    } else {
        None
    };
    let id = uuid::Uuid::new_v4().to_string();
    let folder = root
        .join("outputs/goals")
        .join(gid)
        .join("evidence")
        .join(&id);
    let file = folder.join(&s.filename);
    let now = db::now_string();
    c.execute(
        "INSERT INTO goal_evidence VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            id,
            oid,
            task,
            s.filename,
            file.to_string_lossy(),
            note,
            now,
            key
        ],
    )
    .map_err(sql)?;
    if let Some((day, value)) = observation {
        c.execute("INSERT INTO metric_observations SELECT ?1,?2,COALESCE(MAX(revision),0)+1,?3,?4,?5 FROM metric_observations WHERE objective_id=?1 AND day=?2",params![oid,day.to_string(),id,value,now]).map_err(sql)?;
    }
    db::record_goal_event(
        c,
        gid,
        "evidence_added",
        Some(task),
        &json!({"objectiveId":oid,"title":s.title,"detail":note}).to_string(),
    )?;
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    fs::write(&file, &bytes).map_err(|e| e.to_string())?;
    tx.commit().map_err(sql)?;
    Ok(json!({"evidenceId":id}))
}

pub fn due(c: &Connection, g: &Goal, today: NaiveDate) -> Result<usize, String> {
    if g.status != "active" || g.planning_phase != "executing" || policy::revision(c, &g.id)? == 0 {
        return Ok(0);
    }
    let g = policy::active(c, &g.id)?;
    if g.planning_phase != "executing" {
        return Ok(0);
    }
    let mut count = 0;
    for (id, s) in rules(c, &g.id)?
        .into_iter()
        .filter(|(_, r)| r.kind == "operation")
    {
        let Some(m) = db::get_goal_milestone(c, &s.milestone_id)? else {
            continue;
        };
        if m.status != "in_progress" {
            continue;
        }
        let last: Option<String> = c
            .query_row(
                "SELECT max(day) FROM operation_periods WHERE objective_id=?1",
                [&id],
                |r| r.get(0),
            )
            .map_err(sql)?;
        let mut day = match last {
            Some(day) => day
                .parse::<NaiveDate>()
                .map_err(|e| e.to_string())?
                .succ_opt()
                .ok_or("日期越界")?,
            None => s.start_day,
        };
        let end = s.end_day.unwrap_or(today).min(today);
        while day <= end && count < 100 {
            let tx = c.unchecked_transaction().map_err(sql)?;
            let mut t=Task::new(format!("{} · {}",s.title,day),format!("核对 {day} 当期来源。{}。请交付 {}，附来源和核验记录，调用 submit_goal_evidence，objective_id={id}。历史数据无法核实时报告缺口。",s.title,s.filename),None,true,vec![]);
            t.goal_id = Some(g.id.clone());
            t.milestone_id = Some(m.id.clone());
            t.employee_id = Some(
                m.owner_employee_id
                    .clone()
                    .unwrap_or_else(|| g.owner_employee_id.clone()),
            );
            t.work_dir = g.work_dir.clone();
            t.tags = vec!["goal-period".into()];
            t.auto_approve = true;
            if let Some(emp) = db::get_employee(c, t.employee_id.as_deref().unwrap_or_default())? {
                t.assigned_tool = if emp.runtime_mode == "cloud_llm" {
                    Some(crate::config::CLOUD_LLM_TOOL_KEY.to_owned())
                } else {
                    emp.tool_key
                };
            }
            db::insert_task(c, &t)?;
            c.execute(
                "INSERT INTO operation_periods VALUES(?1,?2,?3)",
                params![id, day.to_string(), t.id],
            )
            .map_err(sql)?;
            tx.commit().map_err(sql)?;
            count += 1;
            day = day.succ_opt().ok_or("日期越界")?;
        }
    }
    Ok(count)
}

pub fn assessments(c: &Connection, gid: &str, today: NaiveDate) -> Result<Vec<Value>, String> {
    let mut rows = Vec::new();
    for (id, s) in rules(c, gid)? {
        let mut stmt=c.prepare("SELECT e.id,e.task_id,e.snapshot_path,e.created_at,t.output_dir,p.day,o.value,o.day FROM goal_evidence e JOIN tasks t ON t.id=e.task_id LEFT JOIN operation_periods p ON p.task_id=e.task_id LEFT JOIN metric_observations o ON o.evidence_id=e.id WHERE e.objective_id=?1 AND t.goal_id=?2 AND t.status='done' ORDER BY e.rowid DESC").map_err(sql)?;
        let mut r = stmt.query(params![id, gid]).map_err(sql)?;
        let mut files = Vec::new();
        let mut valid = 0;
        let mut late = 0;
        let mut observed = None;
        let mut seen = std::collections::HashSet::new();
        while let Some(row) = r.next().map_err(sql)? {
            let task: String = row.get(1).map_err(sql)?;
            let path: String = row.get(2).map_err(sql)?;
            let created: String = row.get(3).map_err(sql)?;
            let output: Option<String> = row.get(4).map_err(sql)?;
            let period: Option<String> = row.get(5).map_err(sql)?;
            let day: Option<String> = row.get(7).map_err(sql)?;
            let key = day
                .clone()
                .or(period.clone())
                .unwrap_or_else(|| task.clone());
            if !seen.insert(key) {
                continue;
            }
            let ok = fs::read(&path).is_ok_and(|b| {
                !b.is_empty()
                    && output.is_some_and(|out| {
                        fs::read(Path::new(&out).join(&s.filename))
                            .is_ok_and(|current| current == b)
                    })
            });
            files.push(json!({"task":task,"path":path,"current":ok,"period":period,"day":day}));
            if !ok {
                continue;
            }
            if period
                .as_ref()
                .is_some_and(|d| created.get(..10).is_some_and(|date| date > d.as_str()))
            {
                late += 1
            }
            valid += 1;
            if day.is_some() && day == s.end_day.map(|d| d.to_string()) {
                observed = row.get::<_, Option<f64>>(6).map_err(sql)?;
            }
        }
        let expected = if s.kind == "operation" {
            (s.end_day.unwrap_or(today).min(today) - s.start_day)
                .num_days()
                .saturating_add(1)
                .max(0)
        } else {
            1
        };
        let status = match s.kind.as_str() {
            "operation" if valid < expected => "missing",
            "operation" if s.end_day.is_none_or(|end| today < end) => "operating",
            "metric" if s.end_day.is_some_and(|end| today < end) => "observing",
            "metric" if observed.is_none() => "missing",
            "metric" if observed < s.target => "missed",
            _ if today < s.start_day || valid == 0 => "missing",
            _ => "met",
        };
        rows.push(json!({"id":id,"rule":s,"status":status,"actual":observed,"verified":valid,"expected":expected,"late":late,"files":files}));
    }
    Ok(rows)
}

fn fingerprint(paths: &[db::MilestoneBaselineArtifact]) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut entries = Vec::new();
    for a in paths {
        let p = Path::new(&a.path);
        if !fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Err("交付基线缺失或已失效".into());
        }
        let mut file = fs::File::open(p).map_err(|e| e.to_string())?;
        let mut digest = Sha256::new();
        use std::io::Read;
        let mut buf = [0u8; 16 * 1024];
        loop {
            let n = file.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            digest.update(&buf[..n]);
        }
        entries.push((&a.path, digest.finalize().to_vec()));
    }
    serde_json::to_string(&entries).map_err(|e| e.to_string())
}

pub fn seal(
    c: &Connection,
    mid: &str,
    paths: &[db::MilestoneBaselineArtifact],
) -> Result<(), String> {
    if paths.is_empty() {
        return Err("验收需要至少一个有效文件".into());
    }
    c.execute(
        "INSERT OR REPLACE INTO goal_seals VALUES(?1,?2)",
        params![mid, fingerprint(paths)?],
    )
    .map_err(sql)?;
    Ok(())
}
pub fn unchanged(c: &Connection, m: &GoalMilestone) -> Result<bool, String> {
    use rusqlite::OptionalExtension;
    let recorded: Option<String> = c
        .query_row(
            "SELECT manifest FROM goal_seals WHERE milestone_id=?1",
            [&m.id],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?;
    Ok(recorded.is_some_and(|v| fingerprint(&m.baseline_artifacts).is_ok_and(|new| new == v)))
}
