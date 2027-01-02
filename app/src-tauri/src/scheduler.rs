use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter};

use crate::config::ConfigBundle;
use crate::db;
use crate::logging;
use crate::runner::{self, EventSink, RunningProc};
use crate::workspace;

/// 通用任务事件驱动唤醒通道：任务创建、审核通过、澄清回复、运行结束时立即唤醒调度器（500ms 防抖合批）
pub static TASK_WAKE: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

pub fn wake_tasks() {
    TASK_WAKE.notify_one();
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SchedulerSkip {
    pub task_id: String,
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SchedulerStatus {
    pub enabled: bool,
    pub last_patrol_at: Option<String>,
    pub scanned: usize,
    pub dispatched: usize,
    pub skipped: Vec<SchedulerSkip>,
    pub next_run_at: Option<String>,
}

fn append_patrol_log(cfg: &Arc<RwLock<ConfigBundle>>, message: &str) {
    if let Ok(bundle) = cfg.read() {
        logging::append_app_log(&bundle.workspace_root, message);
    }
}

/// 自动推进长期目标的里程碑状态：当某里程碑下所有绑定任务均已 `done` 时，
/// 两阶段里程碑验收门禁：
/// 1) 若配置了 `verify_cmd` 先执行脚本门禁；失败则标记 `blocked` 并写 `milestone_verify_failed` 事件；
/// 2) 若启用语义审核（`require_review` 或指定了 `reviewer_employee_id`）且存在可用审核岗位员工，
///    自动派发审查任务并置里程碑为 `verifying`，由审查员调用 `resolve_milestone_review` 终审；
/// 3) 缺少必需的审核员时阻塞。无需审核时归档默认基线并推进阶段。
pub(crate) async fn advance_goal_milestones_for_goal(
    db: &Arc<Mutex<Connection>>,
    cfg: &Arc<RwLock<ConfigBundle>>,
    goal: &db::Goal,
) -> usize {
    if goal.status != "active" || goal.planning_phase != "executing" {
        return 0;
    }
    let (goal, milestones, tasks, run_dir, workspace_root) = {
        let Ok(conn) = db.lock() else {
            return 0;
        };
        // 事件列表可能早于本次计划编辑。授权状态与待执行的命令必须来自同一次读取。
        let Ok(goal) = crate::goal_engine::policy::active(&conn, &goal.id) else {
            return 0;
        };
        if goal.planning_phase != "executing" {
            return 0;
        }
        let milestones = db::list_goal_milestones(&conn, &goal.id).unwrap_or_default();
        if milestones.is_empty() {
            return 0;
        }
        let Ok(tasks) = db::all_goal_tasks(&conn, &goal.id) else {
            return 0;
        };
        let group_wd = db::get_chat_group(&conn, &goal.group_id)
            .ok()
            .flatten()
            .and_then(|g| g.default_work_dir);
        let fallback_root = cfg
            .read()
            .map(|b| b.workspace_root.clone())
            .unwrap_or_else(|_| PathBuf::from("."));
        let resolved_dir = goal
            .work_dir
            .as_deref()
            .or(group_wd.as_deref())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| fallback_root.clone());
        (goal, milestones, tasks, resolved_dir, fallback_root)
    };
    let goal = &goal;

    let mut changed = 0usize;
    for m in &milestones {
        if m.status != "in_progress" {
            continue;
        }
        let bound: Vec<&db::Task> = tasks
            .iter()
            .filter(|t| {
                t.milestone_id.as_deref() == Some(m.id.as_str())
                    && !t.tags.iter().any(|tag| tag == "milestone-review")
            })
            .collect();
        if bound.is_empty() || !bound.iter().all(|t| t.status == "done") {
            continue;
        }

        let ready = db
            .lock()
            .ok()
            .and_then(|c| {
                crate::goal_engine::evidence::assessments(
                    &c,
                    &goal.id,
                    chrono::Local::now().date_naive(),
                )
                .ok()
            })
            .is_some_and(|rows| {
                rows.iter()
                    .filter(|r| r["rule"]["milestoneId"] == m.id)
                    .all(|r| r["status"] == "met")
            });
        if !ready {
            continue;
        }
        // 阶段一：脚本门禁 verify_cmd
        let verify_cmd = m
            .verify_cmd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut verify_detail: Option<String> = None;
        if let Some(cmd) = verify_cmd {
            match runner::run_milestone_verify_command(&run_dir, cmd, 180).await {
                Ok(output) => {
                    verify_detail = Some(output.chars().take(400).collect::<String>());
                }
                Err(err) => {
                    let reason: String = err.chars().take(400).collect();
                    if let Ok(conn) = db.lock() {
                        if db::update_goal_milestone_status(&conn, &m.id, "blocked", Some(&reason))
                            .is_ok()
                        {
                            let payload = json!({
                                "milestoneId": m.id,
                                "seq": m.seq,
                                "title": m.title,
                                "verifyCmd": cmd,
                                "reason": reason,
                            })
                            .to_string();
                            let _ = db::record_goal_event(
                                &conn,
                                &goal.id,
                                "milestone_verify_failed",
                                None,
                                &payload,
                            );
                            changed += 1;
                        }
                    }
                    continue;
                }
            }
        }

        // 阶段二：语义验收门禁（独立审核员工复核）
        let needs_semantic_review = m.require_review || m.reviewer_employee_id.is_some();
        if needs_semantic_review {
            if let Ok(conn) = db.lock() {
                let reviewer = resolve_milestone_reviewer(&conn, goal, m, &bound);
                if let Some(reviewer_emp) = reviewer {
                    let task_lines = bound
                        .iter()
                        .map(|t| format!("- {} (ID: `{}`)", t.title, t.id))
                        .collect::<Vec<_>>()
                        .join("\n");
                    let review_desc = format!(
                        "你作为独立验收审核员，请核验长期目标「{goal_title}」的里程碑 M{seq}「{ms_title}」交付质量。\n\n## 验收标准\n{criteria}\n\n## 本里程碑已完成的交付任务\n{task_lines}\n\n## 审核要求\n1. 逐项核对产出物是否满足上述验收标准、事实数据是否自洽、是否存在遗漏或质量隐患；\n2. 核验完成后，**必须**调用 MCP 工具 `resolve_milestone_review`，传入 `milestone_id: \"{ms_id}\"`、`decision`（approve / reject）、`review_task_id`（当前审查任务 ID）、`reviewer_employee_id` 和 `summary`（给出具体结论或驳回返工清单）；\n3. 若通过，可在 `baseline_paths` 中显式指定需向下游阶段冻结的权威基线文件路径（留空则自动归档本里程碑产物）。",
                        goal_title = goal.title,
                        seq = m.seq,
                        ms_title = m.title,
                        criteria = if m.acceptance_criteria.trim().is_empty() {
                            "请结合里程碑描述与交付物完整性进行综合验收。"
                        } else {
                            m.acceptance_criteria.as_str()
                        },
                        ms_id = m.id,
                    );
                    let mut review_task = db::Task::new(
                        format!("里程碑验收审查：M{} {}", m.seq, m.title),
                        review_desc,
                        if reviewer_emp.runtime_mode == "cloud_llm" {
                            Some(crate::config::CLOUD_LLM_TOOL_KEY.into())
                        } else {
                            reviewer_emp.tool_key.clone()
                        },
                        true,
                        vec![],
                    );
                    review_task.auto_approve = true;
                    review_task.work_dir = Some(run_dir.to_string_lossy().into_owned());
                    review_task.tags = vec!["milestone-review".into()];
                    review_task.description.push_str(&format!(
                        "\nreview_task_id={} reviewer_employee_id={}",
                        review_task.id, reviewer_emp.id
                    ));
                    review_task.goal_id = Some(goal.id.clone());
                    review_task.milestone_id = Some(m.id.clone());
                    review_task.employee_id = Some(reviewer_emp.id.clone());
                    review_task.source_group_id = Some(goal.group_id.clone());
                    if let Err(reason) =
                        crate::goal_engine::queue_review(&conn, goal, m, &review_task)
                    {
                        crate::goal_engine::block_review(&conn, m, &reason);
                    }
                } else {
                    crate::goal_engine::block_review(
                        &conn,
                        m,
                        "无可用的独立审核员，请配置不同于执行人的启用审核岗位。",
                    );
                }
                changed += 1;
            }
            // 要求复核时，任何异常均不得退回自动放行。
            continue;
        }

        // 阶段三：直接完成并自动冻结基线产物
        if let Ok(conn) = db.lock() {
            let Ok(tx) = conn.unchecked_transaction() else {
                continue;
            };
            if !db::get_goal(&tx, &goal.id)
                .ok()
                .flatten()
                .is_some_and(|g| g.status == "active" && g.planning_phase == "executing")
                || !db::get_goal_milestone(&tx, &m.id)
                    .ok()
                    .flatten()
                    .is_some_and(|v| v.status == "in_progress" && v.updated_at == m.updated_at)
            {
                continue;
            }
            let defaults = crate::commands::goals::collect_default_milestone_baselines(
                &tx,
                &workspace_root,
                &goal.id,
                &m.id,
                m.review_task_id.as_deref(),
            );
            if !defaults.is_empty() {
                if crate::goal_engine::evidence::seal(&tx, &m.id, &defaults).is_err()
                    || db::set_goal_milestone_baselines(&tx, &m.id, &defaults).is_err()
                {
                    continue;
                }
            } else if crate::goal_engine::policy::revision(&tx, &goal.id).unwrap_or(1) > 0 {
                drop(tx);
                crate::goal_engine::block_review(&conn, m, "没有可核验的 RESULT.md 交付文件");
                continue;
            }
            if db::update_goal_milestone_status(&tx, &m.id, "completed", None).is_ok() {
                let payload = json!({
                    "milestoneId": m.id,
                    "seq": m.seq,
                    "title": m.title,
                    "verifyCmd": verify_cmd,
                    "detail": verify_detail.unwrap_or_else(|| "该里程碑下全部绑定任务已完成".to_string()),
                })
                .to_string();
                if db::record_goal_event(&tx, &goal.id, "milestone_verified", None, &payload)
                    .is_err()
                    || tx.commit().is_err()
                {
                    continue;
                }
                changed += 1;
            }
        }
    }

    if changed > 0 {
        if let Ok(conn) = db.lock() {
            if let Ok(updated) = db::list_goal_milestones(&conn, &goal.id) {
                let has_active = updated
                    .iter()
                    .any(|m| matches!(m.status.as_str(), "in_progress" | "verifying"));
                if !has_active && !updated.iter().any(|m| m.status == "blocked") {
                    if let Some(next_pending) = updated.iter().find(|m| m.status == "pending") {
                        let _ = db::update_goal_milestone_status(
                            &conn,
                            &next_pending.id,
                            "in_progress",
                            None,
                        );
                    }
                }
                if !updated.is_empty()
                    && updated.iter().all(|m| m.status == "completed")
                    && goal.planning_phase == "executing"
                {
                    let _ = db::update_goal_planning_phase(&conn, &goal.id, "verifying");
                    let _ = crate::commands::goals::compile_goal_final_report_inner(
                        &conn,
                        &workspace_root,
                        &goal.id,
                    );
                }
            }
        }
    }

    changed
}

/// 解析里程碑独立验收审核员：优先取里程碑显式指定的 `reviewer_employee_id`，否则在群成员中查找审核/质检岗位。
fn resolve_milestone_reviewer(
    conn: &Connection,
    goal: &db::Goal,
    milestone: &db::GoalMilestone,
    bound: &[&db::Task],
) -> Option<db::DigitalEmployee> {
    let all = db::list_employees(conn, true).unwrap_or_default();
    let valid = |e: &db::DigitalEmployee| {
        e.enabled
            && e.permission_level != "readonly"
            && crate::mcp::client::matches_tool_whitelist(
                "resolve_milestone_review",
                &e.allowed_mcp_tools,
            )
            && crate::mcp::tools::is_reviewer_employee(e)
            && !bound
                .iter()
                .any(|t| t.employee_id.as_deref() == Some(&e.id))
    };
    if let Some(rid) = milestone
        .reviewer_employee_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return all.into_iter().find(|e| e.id == rid && valid(e));
    }
    let group_members: HashSet<String> = db::get_chat_group(conn, &goal.group_id)
        .ok()
        .flatten()
        .map(|g| g.member_ids.into_iter().collect())
        .unwrap_or_default();
    all.into_iter()
        .find(|e| valid(e) && (group_members.is_empty() || group_members.contains(&e.id)))
}

/// 解析数据库中常见时间戳（兼容 RFC3339 与 `db::now_string()` 的本地 `%Y-%m-%d %H:%M:%S` 格式）。
fn parse_db_timestamp(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&chrono::Utc));
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        use chrono::TimeZone;
        if let Some(local_dt) = chrono::Local.from_local_datetime(&naive).earliest() {
            return Some(local_dt.with_timezone(&chrono::Utc));
        }
        return Some(chrono::Utc.from_utc_datetime(&naive));
    }
    None
}

/// 长期目标执行态停滞看门狗：
/// 按工作线检查最早一项未推进的任务，预算或观察期等待单独处理。
/// 首次超时写入 `goal_stalled` 事件触发阶段负责人自救；若连续停滞（已有 `last_stall_alert_at`），标记 `escalateHuman: true` 升级人工介入。
pub(crate) fn detect_stalled_executing_goals(
    conn: &Connection,
    now: &chrono::DateTime<chrono::Utc>,
) -> Vec<(String, String, bool)> {
    let goals = db::list_active_executing_goals(conn).unwrap_or_default();
    let now_str = now
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let mut stalled = Vec::new();
    for goal in goals {
        if goal.stall_timeout_minutes <= 0 {
            continue;
        }
        let timeout_mins = goal.stall_timeout_minutes.max(5);
        let candidates = crate::goal_engine::progress_times(conn, &goal);
        let latest_ts = candidates
            .iter()
            .filter_map(|s| parse_db_timestamp(s))
            .min();
        let Some(last_active) = latest_ts else {
            continue;
        };
        let prior = goal
            .last_stall_alert_at
            .as_deref()
            .and_then(parse_db_timestamp)
            .filter(|at| *at >= last_active);
        let elapsed_mins = now
            .signed_duration_since(prior.unwrap_or(last_active))
            .num_minutes();
        if elapsed_mins < timeout_mins {
            continue;
        }
        let escalate_human = prior.is_some();
        let payload = json!({
            "title": format!("目标已停滞 {} 分钟（阈值 {} 分钟）", elapsed_mins, timeout_mins),
            "stalledMinutes": elapsed_mins,
            "timeoutMinutes": timeout_mins,
            "escalateHuman": escalate_human,
        })
        .to_string();
        if db::record_goal_event(conn, &goal.id, "goal_stalled", None, &payload).is_ok() {
            let _ = db::mark_goal_stall_alert(conn, &goal.id, &now_str);
            stalled.push((goal.id, goal.title, escalate_human));
        }
    }
    stalled
}

/// 主动工作引擎：定时巡检待办任务，在额度与并发允许时自动派发
pub fn start_scheduler(
    app: AppHandle,
    db: Arc<Mutex<Connection>>,
    cfg: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    status: Arc<Mutex<SchedulerStatus>>,
    sink: Arc<dyn EventSink>,
) {
    tauri::async_runtime::spawn(async move {
        let mut full_patrol = Instant::now();
        let mut tasks_woken = false;
        loop {
            let goals_only = Instant::now() < full_patrol;
            let dispatch_all_tasks = !goals_only || tasks_woken;
            tasks_woken = false;
            let (enabled, interval_seconds, max_concurrency, cli_tools, ordered_cli_tools) = {
                match cfg.read() {
                    Ok(bundle) => {
                        let mut cli = HashSet::new();
                        let mut ordered_cli = Vec::new();
                        for key in crate::config::ordered_tool_keys(&bundle.tools.tools) {
                            if let Some(tool) = bundle.tools.tools.get(&key) {
                                if tool.mode == "cli" {
                                    cli.insert(key.clone());
                                    ordered_cli.push((key, tool.clone()));
                                }
                            }
                        }
                        (
                            bundle.tools.scheduler.enabled,
                            bundle.tools.scheduler.interval_seconds.clamp(10, 3600),
                            bundle.tools.scheduler.max_concurrency.max(1),
                            cli,
                            ordered_cli,
                        )
                    }
                    Err(_) => (false, 60, 1, HashSet::new(), Vec::new()),
                }
            };

            if enabled {
                // 1. 先检查并触发到期的定时触发器（Cron / 周期任务）
                let now_str = db::now_string();
                let due_triggers = match db.lock() {
                    Ok(conn) => db::list_due_triggers(&conn, &now_str).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                if !goals_only && !due_triggers.is_empty() {
                    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
                    let mut fired = 0usize;
                    if let Ok(conn) = db.lock() {
                        for trigger in due_triggers {
                            let title = trigger.task_title.replace("{date}", &today);
                            let desc = trigger.task_description.replace("{date}", &today);
                            let inserted_count: usize = if let Some(pb_id) = trigger
                                .playbook_id
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                match crate::commands::autonomy::build_playbook_tasks(
                                    &conn,
                                    pb_id,
                                    &title,
                                    trigger.work_dir.clone(),
                                    trigger.assigned_tool.clone(),
                                    trigger.verify_cmd.clone(),
                                    trigger.auto_run,
                                ) {
                                    Ok(mut tasks) => {
                                        let mut ok_cnt = 0usize;
                                        for t in &mut tasks {
                                            if !trigger.context_doc_ids.is_empty() {
                                                t.context_doc_ids = trigger.context_doc_ids.clone();
                                            }
                                            if crate::projects::bind_source(
                                                &conn,
                                                t,
                                                Some(format!("trigger:{}", trigger.id)),
                                            )
                                            .is_ok()
                                                && db::insert_task(&conn, t).is_ok()
                                            {
                                                ok_cnt += 1;
                                            }
                                        }
                                        ok_cnt
                                    }
                                    Err(_) => 0,
                                }
                            } else {
                                let emp = trigger
                                    .employee_id
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .and_then(|eid| db::get_employee(&conn, eid).ok().flatten());
                                let resolved_tool = trigger
                                    .assigned_tool
                                    .clone()
                                    .or_else(|| emp.as_ref().and_then(|e| e.tool_key.clone()));
                                let mut task = db::Task::new(
                                    title.clone(),
                                    desc,
                                    resolved_tool,
                                    trigger.auto_run,
                                    trigger.context_doc_ids.clone(),
                                );
                                task.employee_id = emp.as_ref().map(|e| e.id.clone());
                                task.work_dir = trigger.work_dir.clone().or_else(|| {
                                    emp.as_ref().and_then(|e| e.default_work_dir.clone())
                                });
                                task.verify_cmd = trigger.verify_cmd.clone().or_else(|| {
                                    emp.as_ref().and_then(|e| e.default_verify_cmd.clone())
                                });
                                task.auto_approve = trigger.auto_approve;
                                task.max_retries = trigger.max_retries;
                                task.priority = trigger.priority;
                                task.tags = trigger.tags.clone();
                                usize::from(
                                    crate::projects::insert_event(
                                        &conn,
                                        &mut task,
                                        Some(format!("trigger:{}", trigger.id)),
                                        trigger.next_run_at.as_deref(),
                                    )
                                    .is_ok(),
                                )
                            };
                            if inserted_count > 0 {
                                fired += inserted_count;
                                if let Ok(next_at) = db::compute_next_run(
                                    &trigger.schedule_kind,
                                    &trigger.schedule_value,
                                ) {
                                    let _ = db::mark_trigger_fired(
                                        &conn,
                                        &trigger.id,
                                        &now_str,
                                        &next_at,
                                    );
                                }
                                sink.notify(
                                    "定时触发器已生成任务",
                                    &if inserted_count > 1 {
                                        format!(
                                            "流水线「{}」已生成 {} 个串联任务",
                                            title, inserted_count
                                        )
                                    } else {
                                        format!("「{}」已自动加入待办队列", title)
                                    },
                                );
                            }
                        }
                    }
                    if fired > 0 {
                        let _ = app.emit(
                            "tasks-changed",
                            json!({ "reason": "trigger-fired", "count": fired }),
                        );
                    }
                }

                // 1.5 检查并触发到期的长期目标心跳（每日站会 / 定期巡检 + A2A 协同接力）
                let due_goals = match db.lock() {
                    Ok(conn) => db::list_due_goals(&conn, &now_str).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                for goal in due_goals {
                    match crate::chat_orchestrator::trigger_goal_heartbeat(
                        &app, &db, &cfg, &running, &goal.id, false,
                    ) {
                        Ok(_) => {
                            append_patrol_log(
                                &cfg,
                                &format!(
                                    "[scheduler] 已触发长期目标站会：{} ({})",
                                    goal.title, goal.id
                                ),
                            );
                        }
                        Err(err) => {
                            append_patrol_log(
                                &cfg,
                                &format!(
                                    "[scheduler] 跳过长期目标站会 {} ({}): {}",
                                    goal.title, goal.id, err
                                ),
                            );
                        }
                    }
                }

                let targets = db
                    .lock()
                    .ok()
                    .and_then(|c| db::list_active_executing_goals(&c).ok())
                    .unwrap_or_default();
                for goal in targets {
                    let changes = db
                        .lock()
                        .map_err(|_| "数据库不可用".to_string())
                        .and_then(|c| {
                            let n = crate::goal_engine::evidence::due(
                                &c,
                                &goal,
                                chrono::Local::now().date_naive(),
                            )?;
                            crate::goal_engine::planner::reconcile(&c, &goal).map(|more| n + more)
                        });
                    match changes {
                        Ok(n) if n > 0 => {
                            let _ = app
                                .emit("tasks-changed", json!({"reason":"goal-planned","count":n}));
                        }
                        Err(e) => append_patrol_log(
                            &cfg,
                            &format!("[scheduler] 目标 {} 排程失败 {e}", goal.id),
                        ),
                        _ => {}
                    }
                }
                // 1.55 逐工作线检查长期待办、运行和待审任务
                let stalled_goals = match db.lock() {
                    Ok(conn) => detect_stalled_executing_goals(&conn, &chrono::Utc::now()),
                    Err(_) => Vec::new(),
                };
                for (gid, gtitle, escalate) in stalled_goals {
                    append_patrol_log(
                        &cfg,
                        &format!(
                            "[scheduler] 检测到长期目标停滞 {} ({})，{}",
                            gtitle,
                            gid,
                            if escalate {
                                "已连续停滞，升级人工介入"
                            } else {
                                "已写入 goal_stalled 事件唤醒阶段负责人"
                            }
                        ),
                    );
                }

                // 1.6 消费长期目标事件流：先执行里程碑自动验收门禁，再按冷却窗口即时唤醒目标负责人
                let event_goals = match db.lock() {
                    Ok(conn) => db::list_goals_with_pending_events(&conn).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                for goal in event_goals {
                    let ms_changed = advance_goal_milestones_for_goal(&db, &cfg, &goal).await;
                    if ms_changed > 0 {
                        let _ = app.emit("goals-changed", json!({ "goalId": goal.id }));
                    }
                    match crate::chat_orchestrator::trigger_goal_event_wakeup(
                        &app, &db, &cfg, &running, &goal.id,
                    ) {
                        Ok(Some(_)) => {
                            append_patrol_log(
                                &cfg,
                                &format!(
                                    "[scheduler] 已事件驱动唤醒长期目标：{} ({})",
                                    goal.title, goal.id
                                ),
                            );
                        }
                        Ok(None) => {}
                        Err(err) => {
                            append_patrol_log(
                                &cfg,
                                &format!(
                                    "[scheduler] 跳过长期目标事件唤醒 {} ({}): {}",
                                    goal.title, goal.id, err
                                ),
                            );
                        }
                    }
                }

                // 2. 扫描待办队列并按优先级派发
                let pending = match db.lock() {
                    Ok(conn) => db::auto_pending(&conn).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                let scanned = pending.len();
                let mut skipped: Vec<SchedulerSkip> = Vec::new();
                let mut candidates: Vec<(db::Task, Option<String>)> = Vec::new();
                for task in pending {
                    if !task.auto_run || (!dispatch_all_tasks && task.goal_id.is_none()) {
                        continue;
                    }
                    // 校验前置依赖链：全部前置任务必须已 done，否则暂缓派发
                    if !task.depends_on.is_empty() {
                        let mut waiting = Vec::new();
                        let mut failed_deps = Vec::new();
                        if let Ok(conn) = db.lock() {
                            for dep_id in &task.depends_on {
                                match db::get_task(&conn, dep_id).ok().flatten() {
                                    Some(dep) if dep.status == "done" => {}
                                    Some(dep) if dep.status == "failed" => {
                                        failed_deps.push(dep.title);
                                    }
                                    Some(dep) => waiting.push(dep.title),
                                    None => waiting.push(dep_id.clone()),
                                }
                            }
                        }
                        if !failed_deps.is_empty() {
                            skipped.push(SchedulerSkip {
                                task_id: task.id.clone(),
                                title: task.title.clone(),
                                reason: format!("前置任务已失败：{}", failed_deps.join("、")),
                            });
                            continue;
                        }
                        if !waiting.is_empty() {
                            skipped.push(SchedulerSkip {
                                task_id: task.id.clone(),
                                title: task.title.clone(),
                                reason: format!("等待前置任务完成：{}", waiting.join("、")),
                            });
                            continue;
                        }
                    }

                    let cloud_ready = cfg
                        .read()
                        .map(|b| crate::cloud_llm::load_config(&b.workspace_root).is_chat_ready())
                        .unwrap_or(false);
                    match task.assigned_tool.clone() {
                        None => {
                            let emp_cloud = task.employee_id.as_deref().is_some_and(|eid| {
                                db.lock()
                                    .ok()
                                    .and_then(|conn| db::get_employee(&conn, eid).ok().flatten())
                                    .is_some_and(|e| e.runtime_mode == "cloud_llm")
                            });
                            if emp_cloud && cloud_ready {
                                candidates.push((
                                    task,
                                    Some(crate::config::CLOUD_LLM_TOOL_KEY.to_string()),
                                ));
                            } else {
                                // 数据驱动智能路由：优先按同目录/同标签/全局历史通过率与耗时挑选最优可用 CLI 工具
                                let auto_key = db.lock().ok().and_then(|conn| {
                                    crate::advisor::recommend_tool_for_task(
                                        &conn,
                                        &ordered_cli_tools,
                                        task.work_dir.as_deref(),
                                        &task.tags,
                                    )
                                    .map(|rec| rec.tool_key)
                                });
                                match auto_key {
                                    Some(key) => candidates.push((task, Some(key))),
                                    None if cloud_ready => candidates.push((
                                        task,
                                        Some(crate::config::CLOUD_LLM_TOOL_KEY.to_string()),
                                    )),
                                    None => skipped.push(SchedulerSkip {
                                        task_id: task.id.clone(),
                                        title: task.title.clone(),
                                        reason: "未分配 AI 工具，且当前无可用 CLI 或云端模型"
                                            .to_string(),
                                    }),
                                }
                            }
                        }
                        Some(ref key) if key == crate::config::CLOUD_LLM_TOOL_KEY => {
                            if cloud_ready {
                                candidates.push((task, Some(key.clone())));
                            } else {
                                skipped.push(SchedulerSkip {
                                    task_id: task.id.clone(),
                                    title: task.title.clone(),
                                    reason: "任务指定云端大模型直跑，但尚未完成云端模型配置"
                                        .to_string(),
                                });
                            }
                        }
                        Some(key) if !cli_tools.contains(&key) => skipped.push(SchedulerSkip {
                            task_id: task.id.clone(),
                            title: task.title.clone(),
                            reason: format!("工具 {key} 不是 CLI/云端模式或未在配置中启用"),
                        }),
                        Some(key) => candidates.push((task, Some(key))),
                    }
                }

                let active = running
                    .lock()
                    .map(|m| runner::active_task_count(&m))
                    .unwrap_or(max_concurrency);
                let mut slots = max_concurrency.saturating_sub(active);
                let mut dispatched = 0usize;
                // 同工作目录并发互斥：不同目录可并行，同一目录自动串行排队避免互相覆盖文件
                let mut batch_claimed_dirs: HashSet<String> = HashSet::new();
                for (task, resolved_tool_key) in candidates {
                    if slots == 0 {
                        skipped.push(SchedulerSkip {
                            task_id: task.id.clone(),
                            title: task.title.clone(),
                            reason: format!("并发已满（{}）", max_concurrency),
                        });
                        continue;
                    }
                    if let Some(ref wd) = task.work_dir {
                        let wd_key = runner::normalize_work_dir_key(wd);
                        let occupied_by_running = running
                            .lock()
                            .ok()
                            .and_then(|m| runner::work_dir_busy_by(&m, wd, Some(&task.id)))
                            .is_some();
                        if occupied_by_running || batch_claimed_dirs.contains(&wd_key) {
                            skipped.push(SchedulerSkip {
                                task_id: task.id.clone(),
                                title: task.title.clone(),
                                reason: "工作目录正被其他运行中任务占用，等待串行执行".to_string(),
                            });
                            continue;
                        }
                    }
                    let task_wd_key = task.work_dir.as_deref().map(runner::normalize_work_dir_key);
                    match runner::dispatch(
                        db.clone(),
                        cfg.clone(),
                        running.clone(),
                        task.id.clone(),
                        resolved_tool_key,
                        sink.clone(),
                    )
                    .await
                    {
                        Ok(_) => {
                            dispatched += 1;
                            slots -= 1;
                            if let Some(key) = task_wd_key {
                                batch_claimed_dirs.insert(key);
                            }
                            let _ = app.emit(
                                "tasks-changed",
                                json!({ "reason": "auto-dispatch", "taskId": task.id }),
                            );
                        }
                        Err(e) => skipped.push(SchedulerSkip {
                            task_id: task.id.clone(),
                            title: task.title.clone(),
                            reason: e,
                        }),
                    }
                }

                if !goals_only {
                    // 3. 低频自动维护：每 6 小时自动运行零 Token 司南规则体检，每 24 小时自动执行记忆库合并治理
                    if let Ok(root) = cfg.read().map(|b| b.workspace_root.clone()) {
                        let maint = db.lock().ok().and_then(|conn| {
                            crate::advisor::run_scheduled_maintenance(&conn, &root, 6, 24).ok()
                        });
                        if let Some(outcome) = maint {
                            if outcome.rule_scan_ran {
                                append_patrol_log(
                                    &cfg,
                                    &format!(
                                        "[scheduler] 自动规则体检完成：新增 {} 条司南建议",
                                        outcome.insights_created
                                    ),
                                );
                                if outcome.insights_created > 0 {
                                    let _ = app.emit(
                                        "insights-changed",
                                        json!({
                                            "reason": "scheduled-rule-scan",
                                            "count": outcome.insights_created
                                        }),
                                    );
                                    sink.notify(
                                    "司南自动体检发现新建议",
                                    &format!(
                                        "新增 {} 条工作优化建议，可在司南主动简报或参谋面板一键处理",
                                        outcome.insights_created
                                    ),
                                );
                                }
                            }
                            if outcome.memory_consolidate_ran {
                                append_patrol_log(
                                    &cfg,
                                    &format!(
                                    "[scheduler] 自动记忆治理完成：合并冗余 {} 条，归档陈旧 {} 条",
                                    outcome.merged_memories, outcome.archived_memories
                                ),
                                );
                                if outcome.merged_memories > 0 || outcome.archived_memories > 0 {
                                    let _ = app.emit(
                                        "insights-changed",
                                        json!({
                                            "reason": "scheduled-memory-consolidate",
                                            "merged": outcome.merged_memories,
                                            "archived": outcome.archived_memories
                                        }),
                                    );
                                }
                            }
                        }
                        // 3.5 低频自动云端深度复盘（仅当已配置云端模型、距上次 >= 24h 且期间变更任务 >= 5 时异步后台执行）
                        let db_reflect = db.clone();
                        let root_reflect = root.clone();
                        let app_reflect = app.clone();
                        let cfg_reflect = cfg.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Some(res) = crate::advisor::maybe_run_auto_cloud_reflection(
                                db_reflect,
                                &root_reflect,
                            )
                            .await
                            {
                                append_patrol_log(
                                    &cfg_reflect,
                                    &format!("[scheduler] 自动云端深度复盘完成：{}", res.summary),
                                );
                                if res.insights_created > 0 || res.memories_created > 0 {
                                    let _ = app_reflect.emit(
                                        "insights-changed",
                                        json!({
                                            "reason": "auto-cloud-reflection",
                                            "insights": res.insights_created,
                                            "memories": res.memories_created
                                        }),
                                    );
                                }
                            }
                        });
                        // 3.6 后台自动增量语义向量同步（已配置向量模型且存在未索引文档或到达定期刷新周期时静默执行）
                        let db_embed = db.clone();
                        let root_embed = root.clone();
                        let cfg_embed = cfg.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Some(res) =
                                crate::advisor::maybe_run_auto_embedding_sync(db_embed, &root_embed)
                                    .await
                            {
                                if res.newly_indexed > 0 {
                                    append_patrol_log(
                                        &cfg_embed,
                                        &format!(
                                            "[scheduler] 自动语义向量同步完成：新增 {} 篇，已索引 {}/{}（{}）",
                                            res.newly_indexed,
                                            res.total_indexed,
                                            res.total_docs,
                                            res.model
                                        ),
                                    );
                                }
                            }
                        });
                    }

                    let next_run_at = (chrono::Local::now()
                        + chrono::Duration::seconds(interval_seconds as i64))
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string();
                    if let Ok(mut guard) = status.lock() {
                        // 只在有意义的状态变化时通知前端，避免每轮巡检无条件 emit
                        let changed = !guard.enabled
                            || guard.scanned != scanned
                            || guard.dispatched != dispatched
                            || guard.skipped != skipped;
                        *guard = SchedulerStatus {
                            enabled: true,
                            last_patrol_at: Some(db::now_string()),
                            scanned,
                            dispatched,
                            skipped: skipped.clone(),
                            next_run_at: Some(next_run_at),
                        };
                        if changed {
                            let _ = app.emit("scheduler-status", guard.clone());
                        }
                    }
                    append_patrol_log(
                        &cfg,
                        &format!(
                            "[scheduler] 巡检完成：待办 {scanned}，派发 {dispatched}，跳过 {}",
                            skipped.len()
                        ),
                    );
                    for skip in &skipped {
                        append_patrol_log(
                            &cfg,
                            &format!(
                                "[scheduler] 跳过任务 {}（{}）：{}",
                                skip.task_id, skip.title, skip.reason
                            ),
                        );
                    }
                }
            } else if let Ok(mut guard) = status.lock() {
                let changed = guard.enabled || guard.last_patrol_at.is_none();
                guard.enabled = false;
                guard.next_run_at = None;
                if changed {
                    let _ = app.emit("scheduler-status", guard.clone());
                }
            }

            if !enabled || !goals_only {
                full_patrol = Instant::now()
                    + Duration::from_secs(if enabled { interval_seconds } else { 5 });
            }
            let wait = full_patrol.saturating_duration_since(Instant::now());
            tokio::select! {
                _=tokio::time::sleep(wait)=>{},
                _=crate::goal_engine::WAKE.notified(),if enabled=>{
                    // Combine bursts of upstream completions.
                    tokio::time::sleep(Duration::from_millis(500)).await;
                },
                _=TASK_WAKE.notified(),if enabled=>{
                    tasks_woken = true;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        }
    });
}

/// 监听 data/meetings 与 data/knowledge 目录，自动把外部新增或修改的 Markdown 同步进数据库
pub fn start_meeting_watcher(
    app: AppHandle,
    db: Arc<Mutex<Connection>>,
    cfg: Arc<RwLock<ConfigBundle>>,
    slot: Arc<Mutex<Option<notify::RecommendedWatcher>>>,
    active_imports: Arc<AtomicUsize>,
) -> Result<(), String> {
    if let Ok(mut guard) = slot.lock() {
        guard.take();
    }
    let root = cfg
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let meetings: PathBuf = root.join("data").join("meetings");
    let knowledge: PathBuf = root.join("data").join("knowledge");
    std::fs::create_dir_all(&meetings).map_err(|e| format!("创建会议目录失败: {e}"))?;
    std::fs::create_dir_all(&knowledge).map_err(|e| format!("创建知识库目录失败: {e}"))?;

    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })
    .map_err(|e| format!("创建文件监听器失败: {e}"))?;
    watcher
        .watch(&meetings, RecursiveMode::Recursive)
        .map_err(|e| format!("监听会议目录失败: {e}"))?;
    watcher
        .watch(&knowledge, RecursiveMode::Recursive)
        .map_err(|e| format!("监听知识库目录失败: {e}"))?;

    if let Ok(mut guard) = slot.lock() {
        *guard = Some(watcher);
    }

    std::thread::spawn(move || {
        let mut last_emit: Option<Instant> = None;
        while let Ok(res) = rx.recv() {
            let Ok(event) = res else { continue };
            if matches!(event.kind, notify::EventKind::Access(_)) {
                continue;
            }
            // 合并同一批突发的文件系统事件，避免逐个触发全量扫描
            while rx.try_recv().is_ok() {}
            if active_imports.load(Ordering::Relaxed) > 0 {
                continue;
            }
            if let Some(last) = last_emit {
                if last.elapsed() < Duration::from_millis(700) {
                    continue;
                }
            }
            last_emit = Some(Instant::now());
            let auto_extract = cfg
                .read()
                .map(|b| b.tools.scheduler.auto_extract_meeting_todos)
                .unwrap_or(false);
            let Ok(conn) = db.lock() else { continue };
            match workspace::sync_documents(&conn, &root) {
                Ok(added) => {
                    let mut created_todos = 0usize;
                    let mut advisor_hits = 0usize;
                    for doc in added {
                        if doc.doc_type == "meeting" {
                            let _ = app.emit(
                                "meeting-added",
                                json!({ "title": doc.title, "relPath": doc.rel_path }),
                            );
                            if let Ok(ingested) =
                                crate::advisor::ingest_meeting_document(&conn, &root, &doc)
                            {
                                advisor_hits +=
                                    ingested.insights_created + ingested.memories_created;
                            }
                            if auto_extract {
                                if let Ok(raw) = workspace::read_document(&root, &doc.rel_path) {
                                    let todos = workspace::extract_todos(&raw);
                                    for todo in todos {
                                        let mut task = db::Task::new(
                                            todo.text,
                                            format!("由会议纪要「{}」自动提取", doc.title),
                                            None,
                                            false,
                                            vec![doc.id.clone()],
                                        );
                                        task.tags = vec!["会议待办".to_string()];
                                        if db::insert_task(&conn, &task).is_ok() {
                                            created_todos += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if created_todos > 0 {
                        let _ = app.emit(
                            "tasks-changed",
                            json!({ "reason": "meeting-auto-extract", "count": created_todos }),
                        );
                    }
                    if advisor_hits > 0 {
                        let _ = app.emit(
                            "insights-changed",
                            json!({ "reason": "meeting-semantic-ingest", "count": advisor_hits }),
                        );
                    }
                    let _ = app.emit("documents-changed", json!({}));
                    drop(conn);
                }
                Err(e) => {
                    logging::append_app_log(&root, &format!("[watcher] 同步文档失败: {e}"));
                }
            }
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn advance_goal_milestones_verifies_pass_promotes_next_and_blocks_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("sched.db")).unwrap();
        let bundle = crate::config::load_config(dir.path()).unwrap();
        let goal = db::insert_goal(
            &conn,
            &db::GoalInput {
                project_id: None,
                title: "里程碑自动验收测试".to_string(),
                description: String::new(),
                success_criteria: String::new(),
                status: Some("active".to_string()),
                group_id: "grp-1".to_string(),
                owner_employee_id: "emp-1".to_string(),
                work_dir: Some(dir.path().to_string_lossy().to_string()),
                schedule_kind: Some("daily".to_string()),
                schedule_value: Some("09:30".to_string()),
                max_hops: Some(2),
                daily_turn_budget: Some(8),
                current_state: None,
                planning_phase: Some("executing".to_string()),
                daily_token_budget: None,
                total_token_budget: None,
                stall_timeout_minutes: None,
            },
        )
        .unwrap();

        let milestones = db::upsert_goal_milestones(
            &conn,
            &goal.id,
            &[
                db::GoalMilestoneInput {
                    id: None,
                    seq: Some(1),
                    title: "M1 通过门禁".to_string(),
                    description: String::new(),
                    acceptance_criteria: String::new(),
                    verify_cmd: Some("echo milestone-ok".to_string()),
                    status: Some("in_progress".to_string()),
                    blocked_reason: None,
                    owner_employee_id: None,
                    reviewer_employee_id: None,
                    require_review: Some(false),
                    baseline_artifacts: None,
                },
                db::GoalMilestoneInput {
                    id: None,
                    seq: Some(2),
                    title: "M2 失败门禁".to_string(),
                    description: String::new(),
                    acceptance_criteria: String::new(),
                    verify_cmd: Some("exit 1".to_string()),
                    status: Some("pending".to_string()),
                    blocked_reason: None,
                    owner_employee_id: None,
                    reviewer_employee_id: None,
                    require_review: Some(false),
                    baseline_artifacts: None,
                },
            ],
        )
        .unwrap();
        let m1_id = milestones[0].id.clone();
        let m2_id = milestones[1].id.clone();

        let mut t1 = db::Task::new("M1 任务".into(), String::new(), None, false, vec![]);
        t1.goal_id = Some(goal.id.clone());
        t1.milestone_id = Some(m1_id.clone());
        t1.status = "done".to_string();
        db::insert_task(&conn, &t1).unwrap();

        let mut t2 = db::Task::new("M2 任务".into(), String::new(), None, false, vec![]);
        t2.goal_id = Some(goal.id.clone());
        t2.milestone_id = Some(m2_id.clone());
        t2.status = "todo".to_string();
        db::insert_task(&conn, &t2).unwrap();

        let db_arc = Arc::new(Mutex::new(conn));
        let cfg_arc = Arc::new(RwLock::new(bundle));

        // 第一轮：M1 绑定任务已全部 done，verify_cmd 成功 -> M1 completed，M2 自动推进为 in_progress
        let changed1 = advance_goal_milestones_for_goal(&db_arc, &cfg_arc, &goal).await;
        assert_eq!(changed1, 1);
        {
            let conn = db_arc.lock().unwrap();
            let m1 = db::get_goal_milestone(&conn, &m1_id).unwrap().unwrap();
            let m2 = db::get_goal_milestone(&conn, &m2_id).unwrap().unwrap();
            assert_eq!(m1.status, "completed");
            assert_eq!(m2.status, "in_progress");
            let events = db::list_unhandled_goal_events(&conn, Some(&goal.id), 10).unwrap();
            assert!(events.iter().any(|e| e.event_type == "milestone_verified"));
        }

        // 第二轮：将 M2 任务置为 done，但 verify_cmd 返回 exit 1 -> M2 标记 blocked 并记录失败事件
        {
            let conn = db_arc.lock().unwrap();
            db::set_task_status(&conn, &t2.id, "done", Some(100)).unwrap();
            db::update_goal_planning_phase(&conn, &goal.id, "awaiting_approval").unwrap();
        }
        // 旧事件仍指向执行中目标。重新审批前不得执行新命令或标记阻塞。
        assert_eq!(
            advance_goal_milestones_for_goal(&db_arc, &cfg_arc, &goal).await,
            0
        );
        {
            let conn = db_arc.lock().unwrap();
            assert_eq!(
                db::get_goal_milestone(&conn, &m2_id)
                    .unwrap()
                    .unwrap()
                    .status,
                "in_progress"
            );
            db::update_goal_planning_phase(&conn, &goal.id, "executing").unwrap();
        }
        let changed2 = advance_goal_milestones_for_goal(&db_arc, &cfg_arc, &goal).await;
        assert_eq!(changed2, 1);
        {
            let conn = db_arc.lock().unwrap();
            let m2 = db::get_goal_milestone(&conn, &m2_id).unwrap().unwrap();
            assert_eq!(m2.status, "blocked");
            assert!(m2
                .blocked_reason
                .as_deref()
                .unwrap_or("")
                .contains("退出码"));
            let events = db::list_unhandled_goal_events(&conn, Some(&goal.id), 20).unwrap();
            assert!(events
                .iter()
                .any(|e| e.event_type == "milestone_verify_failed"));
        }

        // 第三轮：把 M2 改为无 verify_cmd 且恢复 in_progress，验证全完成自动切换目标阶段为 verifying
        {
            let conn = db_arc.lock().unwrap();
            db::upsert_goal_milestones(
                &conn,
                &goal.id,
                &[db::GoalMilestoneInput {
                    id: Some(m2_id.clone()),
                    seq: Some(2),
                    title: "M2 修复通过".to_string(),
                    description: String::new(),
                    acceptance_criteria: String::new(),
                    verify_cmd: None,
                    status: Some("in_progress".to_string()),
                    blocked_reason: None,
                    owner_employee_id: None,
                    reviewer_employee_id: None,
                    require_review: Some(false),
                    baseline_artifacts: None,
                }],
            )
            .unwrap();
        }
        let changed3 = advance_goal_milestones_for_goal(&db_arc, &cfg_arc, &goal).await;
        assert_eq!(changed3, 1);
        {
            let conn = db_arc.lock().unwrap();
            let updated_goal = db::get_goal(&conn, &goal.id).unwrap().unwrap();
            assert_eq!(updated_goal.planning_phase, "verifying");
            assert!(updated_goal.final_report_path.is_some());
        }
    }

    async fn review_fixture(
        enabled: bool,
    ) -> (tempfile::TempDir, Arc<Mutex<Connection>>, db::GoalMilestone) {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("sched_review.db")).unwrap();
        let bundle = crate::config::load_config(dir.path()).unwrap();

        let reviewer = db::insert_employee(
            &conn,
            &db::EmployeeInput {
                name: "质检审核官".to_string(),
                handle: "qa".to_string(),
                role: Some("质量审查与验收".to_string()),
                profile: None,
                avatar_color: None,
                bio: Some("负责里程碑交付质量终审".to_string()),
                persona_prompt: Some("负责里程碑交付质量终审".to_string()),
                skills: None,
                runtime_mode: Some("cli_agent".to_string()),
                tool_key: Some("claude".to_string()),
                default_work_dir: None,
                default_verify_cmd: None,
                permission_level: None,
                allowed_mcp_tools: None,
                enabled: Some(enabled),
            },
        )
        .unwrap();

        let goal = db::insert_goal(
            &conn,
            &db::GoalInput {
                project_id: None,
                title: "语义验收门禁测试".to_string(),
                description: String::new(),
                success_criteria: "所有产物经过独立审核".to_string(),
                status: Some("active".to_string()),
                group_id: "grp-qa".to_string(),
                owner_employee_id: "emp-1".to_string(),
                work_dir: Some(dir.path().to_string_lossy().to_string()),
                schedule_kind: Some("daily".to_string()),
                schedule_value: Some("09:30".to_string()),
                max_hops: Some(2),
                daily_turn_budget: Some(8),
                current_state: None,
                planning_phase: Some("executing".to_string()),
                daily_token_budget: None,
                total_token_budget: None,
                stall_timeout_minutes: None,
            },
        )
        .unwrap();

        let ms = db::upsert_goal_milestones(
            &conn,
            &goal.id,
            &[db::GoalMilestoneInput {
                id: None,
                seq: Some(1),
                title: "M1 需语义验收".to_string(),
                description: String::new(),
                acceptance_criteria: "交付物需核验口径一致".to_string(),
                verify_cmd: None,
                status: Some("in_progress".to_string()),
                blocked_reason: None,
                owner_employee_id: None,
                reviewer_employee_id: Some(reviewer.id.clone()),
                require_review: Some(true),
                baseline_artifacts: None,
            }],
        )
        .unwrap();
        let m1_id = ms[0].id.clone();

        let mut t1 = db::Task::new("M1 交付任务".into(), String::new(), None, false, vec![]);
        t1.goal_id = Some(goal.id.clone());
        t1.milestone_id = Some(m1_id.clone());
        t1.status = "done".to_string();
        db::insert_task(&conn, &t1).unwrap();

        let db_arc = Arc::new(Mutex::new(conn));
        let cfg_arc = Arc::new(RwLock::new(bundle));
        let changed = advance_goal_milestones_for_goal(&db_arc, &cfg_arc, &goal).await;
        assert_eq!(changed, 1);

        let conn = db_arc.lock().unwrap();
        let updated = db::get_goal_milestone(&conn, &m1_id).unwrap().unwrap();
        drop(conn);
        (dir, db_arc, updated)
    }

    #[tokio::test]
    async fn l4_no_reviewer_never_passes() {
        let (_dir, _db, ms) = review_fixture(false).await;
        assert_eq!(ms.status, "blocked");
        assert!(ms.review_task_id.is_none());
    }
    #[tokio::test]
    async fn l4_review_route_and_protocol() {
        let (dir, db_arc, updated) = review_fixture(true).await;
        let goal = db::get_goal(&db_arc.lock().unwrap(), &updated.goal_id)
            .unwrap()
            .unwrap();
        let conn = db_arc.lock().unwrap();
        let task = db::get_task(&conn, updated.review_task_id.as_deref().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(task.work_dir.as_deref(), dir.path().to_str());
        assert_eq!(task.assigned_tool.as_deref(), Some("claude"));
        assert_eq!(task.tags, vec!["milestone-review"]);
        assert!(task.context_doc_ids.is_empty());
        for arg in ["decision", "summary", "baseline_paths", "review_task_id"] {
            assert!(task.description.contains(arg));
        }
        assert_eq!(updated.status, "verifying");
        assert!(updated.review_task_id.is_some());
        let events = db::list_unhandled_goal_events(&conn, Some(&goal.id), 10).unwrap();
        assert!(events
            .iter()
            .any(|e| e.event_type == "milestone_review_requested"));
    }

    #[test]
    fn detect_stalled_executing_goals_emits_stall_and_escalates_on_repeat() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("stall.db")).unwrap();
        let goal = db::insert_goal(
            &conn,
            &db::GoalInput {
                project_id: None,
                title: "停滞检测测试".to_string(),
                description: String::new(),
                success_criteria: String::new(),
                status: Some("active".to_string()),
                group_id: "grp-stall".to_string(),
                owner_employee_id: "emp-1".to_string(),
                work_dir: None,
                schedule_kind: Some("daily".to_string()),
                schedule_value: Some("09:30".to_string()),
                max_hops: Some(2),
                daily_turn_budget: Some(8),
                current_state: None,
                planning_phase: Some("executing".to_string()),
                daily_token_budget: None,
                total_token_budget: None,
                stall_timeout_minutes: Some(30),
            },
        )
        .unwrap();

        // 模拟 45 分钟后无活跃任务 -> 首次触发 goal_stalled (escalateHuman = false)
        let t1 = chrono::Utc::now() + chrono::Duration::minutes(45);
        let mut stuck = db::Task::new("未派发".into(), String::new(), None, false, vec![]);
        stuck.goal_id = Some(goal.id.clone());
        db::insert_task(&conn, &stuck).unwrap();
        let first = detect_stalled_executing_goals(&conn, &t1);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].0, goal.id);
        assert!(!first[0].2);

        // 再过 45 分钟仍无推进 -> 再次触发 goal_stalled (escalateHuman = true)
        let t2 = t1 + chrono::Duration::minutes(45);
        let second = detect_stalled_executing_goals(&conn, &t2);
        assert_eq!(second.len(), 1);
        assert!(second[0].2);
    }
}
