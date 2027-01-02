use std::collections::HashMap;
use std::path::Path;

use chrono::{Duration, Local};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::db::{self, InsightEvidence, ProactiveInsight, Task, Trigger};
use crate::{memory, workspace};

const INSIGHT_COOLDOWN_DAYS: i64 = 14;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvisorScanResult {
    pub insights_created: usize,
    pub active_insights: usize,
    pub pending_memories: usize,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteInsightResult {
    pub insight: ProactiveInsight,
    pub message: String,
    pub created_task_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingInsight {
    pub kind: Option<String>,
    pub severity: Option<String>,
    pub title: String,
    pub rationale: String,
    #[serde(default)]
    pub evidence: Vec<InsightEvidence>,
    pub action_type: Option<String>,
    #[serde(default)]
    pub action_payload: Value,
    pub fingerprint: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingMemoryProposal {
    pub scope: Option<String>,
    pub scope_key: Option<String>,
    pub category: Option<String>,
    pub content: String,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    pub confidence: Option<f64>,
}

fn normalize_title_pattern(title: &str) -> String {
    let mut out = String::new();
    let mut in_bracket = false;
    for ch in title.chars() {
        if ch == '[' || ch == '【' {
            in_bracket = true;
            continue;
        }
        if ch == ']' || ch == '】' {
            in_bracket = false;
            continue;
        }
        if in_bracket {
            continue;
        }
        if ch.is_ascii_digit() || matches!(ch, '-' | '/' | ':' | '.' | ' ' | '\t') {
            continue;
        }
        out.extend(ch.to_lowercase());
    }
    out
}

fn short_clip(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let head: String = trimmed.chars().take(max_chars).collect();
        format!("{head}…")
    }
}

/// 零 Token 本地规则探针：扫描会议遗漏待办、停滞/高频打回任务、重复周期任务、工具失败率异常
pub fn run_rule_probes(
    conn: &Connection,
    workspace_root: &Path,
) -> Result<AdvisorScanResult, String> {
    let now = db::now_string();
    let since_14d = (Local::now() - Duration::days(14))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let since_5d = (Local::now() - Duration::days(5))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let since_3d = (Local::now() - Duration::days(3))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let since_2d = (Local::now() - Duration::days(2))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let since_30d = (Local::now() - Duration::days(30))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();

    let dismissed_patterns: std::collections::HashSet<String> =
        db::list_recent_dismissed_feedback(conn, 30)
            .unwrap_or_default()
            .into_iter()
            .map(|(title, _)| normalize_title_pattern(&title))
            .filter(|p| p.chars().count() >= 4)
            .collect();
    let is_dismissed_title = |title: &str| {
        let pat = normalize_title_pattern(title);
        pat.chars().count() >= 4 && dismissed_patterns.contains(&pat)
    };

    let mut created = 0usize;

    // 预加载近期任务标题（用于去重比对）
    let recent_tasks = db::search_tasks(conn, None, None, None, 200, 0)?.items;
    let existing_titles_lower: Vec<String> = recent_tasks
        .iter()
        .map(|t| t.title.to_lowercase())
        .collect();

    // ------------------------------------------------------------------ 探针 1：会议遗漏待办
    let meetings = db::list_documents(conn, Some("meeting")).unwrap_or_default();
    let mut missing_todo_added = 0usize;
    for doc in meetings
        .into_iter()
        .filter(|d| d.updated_at >= since_14d)
        .take(15)
    {
        if missing_todo_added >= 3 {
            break;
        }
        let Ok(raw) = workspace::read_document(workspace_root, &doc.rel_path) else {
            continue;
        };
        let todos = workspace::extract_todos(&raw);
        for todo in todos {
            if missing_todo_added >= 3 {
                break;
            }
            let needle = todo.text.trim().to_lowercase();
            if needle.chars().count() < 3 {
                continue;
            }
            let already_tracked = existing_titles_lower
                .iter()
                .any(|t| t.contains(&needle) || needle.contains(t.as_str()));
            if already_tracked {
                continue;
            }
            let insight = ProactiveInsight {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "missing_todo".to_string(),
                severity: "warn".to_string(),
                title: format!("会议遗漏待办：{}", short_clip(&todo.text, 34)),
                rationale: format!(
                    "会议纪要「{}」第 {} 行记录了未勾选待办，但任务工作台中尚未找到对应任务。",
                    doc.title, todo.line
                ),
                evidence: vec![InsightEvidence {
                    kind: "meeting".to_string(),
                    label: doc.title.clone(),
                    target_id: doc.rel_path.clone(),
                }],
                action_type: "create_task".to_string(),
                action_payload: json!({
                    "title": todo.text,
                    "description": format!("源自会议纪要「{}」第 {} 行（由司南规则探针发现）", doc.title, todo.line),
                    "contextDocIds": [doc.id],
                    "tags": ["会议待办"],
                    "priority": 1
                }),
                fingerprint: format!(
                    "missing_todo:{}:{}",
                    doc.id,
                    normalize_title_pattern(&todo.text)
                ),
                status: "new".to_string(),
                user_feedback: None,
                created_at: now.clone(),
                resolved_at: None,
            };
            if !is_dismissed_title(&insight.title)
                && db::upsert_insight_with_cooldown(conn, &insight, INSIGHT_COOLDOWN_DAYS)?
            {
                created += 1;
                missing_todo_added += 1;
            }
        }
    }

    // ------------------------------------------------------------------ 探针 2：停滞 / 反复打回任务
    let mut opt_added = 0usize;
    for task in &recent_tasks {
        if opt_added >= 2 {
            break;
        }
        let is_repeated_retry = task.status != "done" && task.retry_count >= 2;
        let is_stale_todo = task.status == "todo" && task.updated_at <= since_5d;
        if is_repeated_retry {
            let insight = ProactiveInsight {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "task_optimize".to_string(),
                severity: "high".to_string(),
                title: format!("高频重试任务待拆解：{}", short_clip(&task.title, 28)),
                rationale: format!(
                    "该任务已自动重试 {} 次仍未闭环{}。建议拆分为更小粒度的前置分析任务，或补充明确的验收命令（verify_cmd）。",
                    task.retry_count,
                    task.review_note
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map(|n| format!("，最近原因：{}", short_clip(n, 48)))
                        .unwrap_or_default()
                ),
                evidence: vec![InsightEvidence {
                    kind: "task".to_string(),
                    label: task.title.clone(),
                    target_id: task.id.clone(),
                }],
                action_type: "none".to_string(),
                action_payload: json!({ "taskId": task.id }),
                fingerprint: format!("retry_stuck:{}:{}", task.id, task.retry_count),
                status: "new".to_string(),
                user_feedback: None,
                created_at: now.clone(),
                resolved_at: None,
            };
            if !is_dismissed_title(&insight.title)
                && db::upsert_insight_with_cooldown(conn, &insight, INSIGHT_COOLDOWN_DAYS)?
            {
                created += 1;
                opt_added += 1;
            }
        } else if is_stale_todo {
            let insight = ProactiveInsight {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "task_optimize".to_string(),
                severity: "info".to_string(),
                title: format!("待办已停滞超 5 天：{}", short_clip(&task.title, 28)),
                rationale: format!(
                    "任务自 {} 起一直处于待办状态。若仍需推进，建议勾选「自动巡检」或拆小第一步；若已过期可直接归档清理。",
                    &task.updated_at[..task.updated_at.len().min(10)]
                ),
                evidence: vec![InsightEvidence {
                    kind: "task".to_string(),
                    label: task.title.clone(),
                    target_id: task.id.clone(),
                }],
                action_type: "none".to_string(),
                action_payload: json!({ "taskId": task.id }),
                fingerprint: format!("stale_todo:{}", task.id),
                status: "new".to_string(),
                user_feedback: None,
                created_at: now.clone(),
                resolved_at: None,
            };
            if !is_dismissed_title(&insight.title)
                && db::upsert_insight_with_cooldown(conn, &insight, INSIGHT_COOLDOWN_DAYS)?
            {
                created += 1;
                opt_added += 1;
            }
        }
    }

    // ------------------------------------------------------------------ 探针 3：高频重复任务 → 建议沉淀为定时触发器
    let existing_triggers = db::list_triggers(conn).unwrap_or_default();
    let trigger_patterns: Vec<String> = existing_triggers
        .iter()
        .map(|tr| normalize_title_pattern(&tr.task_title))
        .collect();
    let mut pattern_groups: HashMap<String, Vec<&Task>> = HashMap::new();
    for task in &recent_tasks {
        if task.created_at < since_30d {
            continue;
        }
        let pat = normalize_title_pattern(&task.title);
        if pat.chars().count() < 4 {
            continue;
        }
        pattern_groups.entry(pat).or_default().push(task);
    }
    for (pat, group) in pattern_groups {
        if group.len() < 3 || trigger_patterns.iter().any(|p| p == &pat) {
            continue;
        }
        let sample = group[0];
        let insight = ProactiveInsight {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "playbook_suggest".to_string(),
            severity: "info".to_string(),
            title: format!("发现高频重复任务：{}", short_clip(&sample.title, 26)),
            rationale: format!(
                "近 30 天内你已创建 {} 次相似任务（如「{}」），建议一键沉淀为定时触发器以减少手工重复建单。",
                group.len(),
                sample.title
            ),
            evidence: group
                .iter()
                .take(3)
                .map(|t| InsightEvidence {
                    kind: "task".to_string(),
                    label: t.title.clone(),
                    target_id: t.id.clone(),
                })
                .collect(),
            action_type: "create_trigger".to_string(),
            action_payload: json!({
                "name": format!("自动：{}", short_clip(&sample.title, 18)),
                "scheduleKind": "daily",
                "scheduleValue": "09:30",
                "taskTitle": format!("{} {{date}}", short_clip(&sample.title, 30)),
                "taskDescription": sample.description,
                "assignedTool": sample.assigned_tool,
                "workDir": sample.work_dir,
                "tags": sample.tags
            }),
            fingerprint: format!("repeat_pattern:{pat}"),
            status: "new".to_string(),
            user_feedback: None,
            created_at: now.clone(),
            resolved_at: None,
        };
        if !is_dismissed_title(&insight.title)
            && db::upsert_insight_with_cooldown(conn, &insight, INSIGHT_COOLDOWN_DAYS)?
        {
            created += 1;
            break;
        }
    }

    // ------------------------------------------------------------------ 探针 4：CLI 工具失败率异常
    let mut stmt = conn
        .prepare(
            "SELECT COALESCE(tool_key, ''), COUNT(1),
                    SUM(CASE WHEN exit_code IS NOT NULL AND exit_code != 0 THEN 1 ELSE 0 END)
             FROM task_runs
             WHERE mode = 'cli' AND started_at >= ?1 AND tool_key IS NOT NULL
             GROUP BY tool_key",
        )
        .map_err(|e| format!("统计工具失败率失败: {e}"))?;
    let tool_rows = stmt
        .query_map(params![since_30d], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .map_err(|e| format!("读取工具统计失败: {e}"))?;
    for row in tool_rows.flatten() {
        let (tool_key, total_runs, failed_runs) = row;
        if tool_key.is_empty() || total_runs < 3 {
            continue;
        }
        let fail_rate = failed_runs as f64 / total_runs as f64;
        if fail_rate >= 0.4 {
            let pct = (fail_rate * 100.0).round() as i64;
            let insight = ProactiveInsight {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "tool_routing".to_string(),
                severity: "warn".to_string(),
                title: format!("工具 {tool_key} 近 30 天失败率偏高（{pct}%）"),
                rationale: format!(
                    "工具 {tool_key} 近 30 天共执行 {total_runs} 次，其中 {failed_runs} 次异常退出。建议检查 tools.yaml 参数配置、超时阈值或为其配置 fallback_tools 降级工具。"
                ),
                evidence: vec![InsightEvidence {
                    kind: "tool".to_string(),
                    label: format!("{tool_key} ({failed_runs}/{total_runs})"),
                    target_id: tool_key.clone(),
                }],
                action_type: "none".to_string(),
                action_payload: json!({ "toolKey": tool_key }),
                fingerprint: format!("tool_fail_rate:{tool_key}:{pct}"),
                status: "new".to_string(),
                user_feedback: None,
                created_at: now.clone(),
                resolved_at: None,
            };
            if !is_dismissed_title(&insight.title)
                && db::upsert_insight_with_cooldown(conn, &insight, INSIGHT_COOLDOWN_DAYS)?
            {
                created += 1;
            }
        }
    }

    // ------------------------------------------------------------------ 探针 5：数字员工技能 SOP 自进化
    if let Ok(employees) = db::list_employees(conn, true) {
        for emp in employees {
            let emp_tasks: Vec<&Task> = recent_tasks
                .iter()
                .filter(|t| {
                    t.employee_id.as_deref() == Some(emp.id.as_str()) && t.updated_at >= since_30d
                })
                .collect();
            let friction_tasks: Vec<&Task> = emp_tasks
                .iter()
                .copied()
                .filter(|t| {
                    t.status == "failed"
                        || t.retry_count >= 1
                        || t.review_note
                            .as_deref()
                            .map(|s| !s.trim().is_empty())
                            .unwrap_or(false)
                })
                .collect();
            if friction_tasks.len() < 2 {
                continue;
            }
            let mut lessons: Vec<String> = Vec::new();
            for t in friction_tasks.iter().take(4) {
                if let Some(note) = t
                    .review_note
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    lessons.push(format!(
                        "任务「{}」：{}。",
                        short_clip(&t.title, 24),
                        short_clip(note, 80)
                    ));
                } else {
                    lessons.push(format!(
                        "任务「{}」曾发生失败/重试，执行前需先确认边界与验收命令。",
                        short_clip(&t.title, 28)
                    ));
                }
            }
            if lessons.is_empty() {
                continue;
            }
            let skill_name = format!("高频避坑自检（{}）", Local::now().format("%Y-%m"));
            let skill_instructions = format!(
                "基于近 30 天 {} 次复盘记录自动归纳，动手前逐项自检：\n{}",
                friction_tasks.len(),
                lessons
                    .iter()
                    .enumerate()
                    .map(|(i, l)| format!("{}. {l}", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            let insight = ProactiveInsight {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "employee_evolve".to_string(),
                severity: "info".to_string(),
                title: format!("数字员工 @{} 技能自进化提案", emp.handle),
                rationale: format!(
                    "{}（@{}）近 30 天内有 {} 个任务出现打回、失败或重试，建议将关键教训沉淀为其专属技能 SOP，后续派发自动生效。",
                    emp.name,
                    emp.handle,
                    friction_tasks.len()
                ),
                evidence: friction_tasks
                    .iter()
                    .take(3)
                    .map(|t| InsightEvidence {
                        kind: "task".to_string(),
                        label: t.title.clone(),
                        target_id: t.id.clone(),
                    })
                    .collect(),
                action_type: "evolve_employee".to_string(),
                action_payload: json!({
                    "employeeId": emp.id,
                    "employeeName": emp.name,
                    "skillName": skill_name,
                    "skillDescription": "从历史打回与重试记录中自动沉淀的交付自检 SOP",
                    "skillInstructions": skill_instructions
                }),
                fingerprint: format!("employee_evolve:{}:{}", emp.id, friction_tasks.len()),
                status: "new".to_string(),
                user_feedback: None,
                created_at: now.clone(),
                resolved_at: None,
            };
            if !is_dismissed_title(&insight.title)
                && db::upsert_insight_with_cooldown(conn, &insight, INSIGHT_COOLDOWN_DAYS)?
            {
                created += 1;
            }
        }
    }

    // ------------------------------------------------------------------ 探针 6：停滞待审核 / 待澄清任务提醒
    let mut stalled_review_added = 0usize;
    for task in &recent_tasks {
        if stalled_review_added >= 2 {
            break;
        }
        if task.status != "waiting_review" {
            continue;
        }
        let has_clarification = task
            .clarification_question
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        if has_clarification && task.updated_at <= since_2d {
            let insight = ProactiveInsight {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "work_rhythm".to_string(),
                severity: "high".to_string(),
                title: format!("澄清问题已等待超 2 天：{}", short_clip(&task.title, 26)),
                rationale: format!(
                    "任务自 {} 起等待你回复澄清问题（{}），回复后将自动唤醒执行。",
                    &task.updated_at[..task.updated_at.len().min(10)],
                    short_clip(task.clarification_question.as_deref().unwrap_or(""), 60)
                ),
                evidence: vec![InsightEvidence {
                    kind: "task".to_string(),
                    label: task.title.clone(),
                    target_id: task.id.clone(),
                }],
                action_type: "none".to_string(),
                action_payload: json!({ "taskId": task.id }),
                fingerprint: format!("stalled_clarification:{}", task.id),
                status: "new".to_string(),
                user_feedback: None,
                created_at: now.clone(),
                resolved_at: None,
            };
            if !is_dismissed_title(&insight.title)
                && db::upsert_insight_with_cooldown(conn, &insight, INSIGHT_COOLDOWN_DAYS)?
            {
                created += 1;
                stalled_review_added += 1;
            }
        } else if !has_clarification && task.updated_at <= since_3d {
            let insight = ProactiveInsight {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "work_rhythm".to_string(),
                severity: "warn".to_string(),
                title: format!("待审核任务已积压超 3 天：{}", short_clip(&task.title, 26)),
                rationale: format!(
                    "任务自 {} 起停留在待审核状态，建议尽快验收放行（或打回返工），避免阻塞后续依赖任务。",
                    &task.updated_at[..task.updated_at.len().min(10)]
                ),
                evidence: vec![InsightEvidence {
                    kind: "task".to_string(),
                    label: task.title.clone(),
                    target_id: task.id.clone(),
                }],
                action_type: "none".to_string(),
                action_payload: json!({ "taskId": task.id }),
                fingerprint: format!("stalled_review:{}", task.id),
                status: "new".to_string(),
                user_feedback: None,
                created_at: now.clone(),
                resolved_at: None,
            };
            if !is_dismissed_title(&insight.title)
                && db::upsert_insight_with_cooldown(conn, &insight, INSIGHT_COOLDOWN_DAYS)?
            {
                created += 1;
                stalled_review_added += 1;
            }
        }
    }

    let active_insights = db::list_insights(conn, Some("new"), 50)?.len();
    let pending_memories = db::list_memory_items(conn, None, Some("pending_confirm"), 50)?.len();
    let summary = format!(
        "规则体检完成：新增 {created} 条建议，当前待处理建议 {active_insights} 条，待确认记忆 {pending_memories} 条"
    );
    let _ = db::record_reflection_run(
        conn,
        "rule_scan",
        &now,
        0,
        created as i64,
        0,
        "done",
        &summary,
    );

    Ok(AdvisorScanResult {
        insights_created: created,
        active_insights,
        pending_memories,
        summary,
    })
}

/// 构造一次增量 AI 深度认知复盘任务，喂入自上次游标以来的会议、知识变更、任务成败与用户负反馈约束
pub fn create_ai_reflection_task(
    conn: &Connection,
    workspace_root: &Path,
    assigned_tool: Option<String>,
) -> Result<Task, String> {
    let now = db::now_string();
    let cursor = db::latest_reflection_cursor(conn, "ai_reflect")?.unwrap_or_else(|| {
        (Local::now() - Duration::days(7))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
    });

    let docs = db::list_documents(conn, None).unwrap_or_default();
    let recent_docs: Vec<_> = docs
        .into_iter()
        .filter(|d| d.updated_at >= cursor)
        .take(12)
        .collect();
    let recent_tasks = db::search_tasks(conn, None, None, None, 40, 0)?.items;
    let changed_tasks: Vec<_> = recent_tasks
        .into_iter()
        .filter(|t| t.updated_at >= cursor)
        .take(20)
        .collect();
    let dismissed = db::list_recent_dismissed_feedback(conn, 10).unwrap_or_default();
    let user_profile = memory::read_user_profile_for_context(workspace_root);

    let mut desc = String::new();
    desc.push_str(&format!(
        "你是 WorkSinan（司南）的个人工作参谋。请基于自 {cursor} 至今的增量工作数据，深度理解用户当前的日常工作重点、卡点与习惯，提出 **2~5 条高价值、具体可落地** 的改进与优化建议，并提炼值得沉淀的长期记忆提案。\n\n"
    ));

    if !user_profile.is_empty() {
        desc.push_str("### 已知个人工作画像\n");
        desc.push_str(&short_clip(&user_profile, 600));
        desc.push_str("\n\n");
    }

    desc.push_str("### 近期新增/更新的会议与知识库文档\n");
    if recent_docs.is_empty() {
        desc.push_str("（本周期无新增或更新文档）\n");
    } else {
        for doc in &recent_docs {
            desc.push_str(&format!(
                "- [{}] {}（路径：{}，标签：{}）{}\n",
                doc.doc_type,
                doc.title,
                doc.rel_path,
                doc.tags,
                if doc.summary.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", short_clip(&doc.summary, 80))
                }
            ));
        }
    }

    desc.push_str("\n### 近期任务动态（含完成、打回、重试与待办）\n");
    if changed_tasks.is_empty() {
        desc.push_str("（本周期无任务变更）\n");
    } else {
        for t in &changed_tasks {
            let note = t
                .review_note
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| format!(" | 审核备注: {}", short_clip(s, 60)))
                .unwrap_or_default();
            desc.push_str(&format!(
                "- [{}] {}（工具: {}, 重试: {}, 标签: {}）{}\n",
                t.status,
                t.title,
                t.assigned_tool.as_deref().unwrap_or("未指定"),
                t.retry_count,
                t.tags.join("/"),
                note
            ));
        }
    }

    if !dismissed.is_empty() {
        desc.push_str("\n### 负反馈约束（用户曾忽略或纠正，请避免重复提出同类建议）\n");
        for (title, reason) in dismissed {
            if reason.is_empty() {
                desc.push_str(&format!("- 忽略过：{title}\n"));
            } else {
                desc.push_str(&format!("- 忽略过：{title}（用户反馈：{reason}）\n"));
            }
        }
    }

    desc.push_str(
        "\n### 输出要求（重要）\n\
         1. 如需阅读某篇会议或知识库正文，请调用 MCP `read_workspace_doc`。\n\
         2. 分析完成后，**务必调用 MCP `submit_advisor_insights`** 将结构化建议与记忆提案写回司南（建议控制 2~5 条，宁缺毋滥；每条必须说明具体依据与可执行动作，如 `create_task` / `create_trigger` / `update_memory` / `none`）。\n\
         3. 同时在产物目录的 `RESULT.md` 中输出一份简明可读的《司南工作复盘与改进建议》。\n",
    );

    let today = Local::now().format("%Y-%m-%d").to_string();
    let doc_ids: Vec<String> = recent_docs.iter().take(6).map(|d| d.id.clone()).collect();
    let mut task = Task::new(
        format!("[司南认知复盘 {today}] 工作洞察与优化建议"),
        desc,
        assigned_tool,
        true,
        doc_ids,
    );
    task.priority = 1;
    task.tags = vec!["司南复盘".to_string()];
    task.auto_approve = true;
    db::insert_task(conn, &task)?;

    let _ = db::record_reflection_run(
        conn,
        "ai_reflect",
        &now,
        0,
        0,
        0,
        "done",
        &format!("已生成增量 AI 认知复盘任务（覆盖 {cursor} 至今）"),
    );

    Ok(task)
}

/// 批量写入外部 AI / MCP 提交的建议与待确认记忆提案
pub fn submit_advisor_payload(
    conn: &Connection,
    insights: Vec<IncomingInsight>,
    memories: Vec<IncomingMemoryProposal>,
) -> Result<(usize, usize), String> {
    let now = db::now_string();
    let mut insights_created = 0usize;
    for item in insights.into_iter().take(8) {
        let title = item.title.trim();
        if title.is_empty() {
            continue;
        }
        let fp = item
            .fingerprint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("ai_insight:{}", normalize_title_pattern(title)));
        let record = ProactiveInsight {
            id: uuid::Uuid::new_v4().to_string(),
            kind: item
                .kind
                .as_deref()
                .unwrap_or("task_optimize")
                .trim()
                .to_string(),
            severity: item
                .severity
                .as_deref()
                .unwrap_or("info")
                .trim()
                .to_string(),
            title: title.to_string(),
            rationale: item.rationale.trim().to_string(),
            evidence: item.evidence,
            action_type: item
                .action_type
                .as_deref()
                .unwrap_or("none")
                .trim()
                .to_string(),
            action_payload: if item.action_payload.is_null() {
                json!({})
            } else {
                item.action_payload
            },
            fingerprint: fp,
            status: "new".to_string(),
            user_feedback: None,
            created_at: now.clone(),
            resolved_at: None,
        };
        if db::upsert_insight_with_cooldown(conn, &record, INSIGHT_COOLDOWN_DAYS)? {
            insights_created += 1;
        }
    }

    let mut memories_created = 0usize;
    for prop in memories.into_iter().take(8) {
        if prop.content.trim().is_empty() {
            continue;
        }
        let (_item, created) = db::upsert_memory_item(
            conn,
            prop.scope.as_deref().unwrap_or("workflow"),
            prop.scope_key.as_deref().unwrap_or(""),
            prop.category.as_deref().unwrap_or("AI 提炼"),
            &prop.content,
            prop.evidence_refs,
            prop.confidence.unwrap_or(0.75),
            "pending_confirm",
        )?;
        if created {
            memories_created += 1;
        }
    }

    let _ = db::record_reflection_run(
        conn,
        "mcp_submit",
        &now,
        0,
        insights_created as i64,
        memories_created as i64,
        "done",
        &format!("AI 写入 {insights_created} 条建议与 {memories_created} 条待确认记忆"),
    );

    Ok((insights_created, memories_created))
}

/// 一键采纳并执行建议对应的落地动作
pub fn execute_insight_action(
    conn: &Connection,
    workspace_root: &Path,
    insight_id: &str,
) -> Result<ExecuteInsightResult, String> {
    let insight =
        db::get_insight(conn, insight_id)?.ok_or_else(|| "建议不存在或已删除".to_string())?;
    let payload = &insight.action_payload;
    let mut created_task_id = None;
    let message: String;

    match insight.action_type.as_str() {
        "create_task" => {
            let title = payload
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&insight.title)
                .to_string();
            let description = payload
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or(&insight.rationale)
                .to_string();
            let context_doc_ids = payload
                .get("contextDocIds")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let tags = payload
                .get("tags")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let mut task = Task::new(title.clone(), description, None, false, context_doc_ids);
            task.tags = db::normalize_tags(&tags).unwrap_or_default();
            if let Some(p) = payload.get("priority").and_then(Value::as_i64) {
                task.priority = p.clamp(0, 2);
            }
            if let Some(wd) = payload
                .get("workDir")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                task.work_dir = Some(wd.trim().to_string());
            }
            db::insert_task(conn, &task)?;
            created_task_id = Some(task.id);
            message = format!("已根据建议创建待办「{title}」");
        }
        "create_trigger" => {
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&insight.title)
                .to_string();
            let schedule_kind = payload
                .get("scheduleKind")
                .and_then(Value::as_str)
                .unwrap_or("daily")
                .to_string();
            let schedule_value = payload
                .get("scheduleValue")
                .and_then(Value::as_str)
                .unwrap_or("09:30")
                .to_string();
            let task_title = payload
                .get("taskTitle")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&insight.title)
                .to_string();
            let task_description = payload
                .get("taskDescription")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let next_run_at = db::compute_next_run(&schedule_kind, &schedule_value)?;
            let now = db::now_string();
            let trigger = Trigger {
                id: uuid::Uuid::new_v4().to_string(),
                name: name.clone(),
                enabled: true,
                schedule_kind,
                schedule_value,
                task_title,
                task_description,
                assigned_tool: payload
                    .get("assignedTool")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                work_dir: payload
                    .get("workDir")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                verify_cmd: None,
                auto_run: false,
                auto_approve: false,
                max_retries: 1,
                priority: 0,
                tags: payload
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                context_doc_ids: Vec::new(),
                playbook_id: None,
                employee_id: None,
                last_run_at: None,
                next_run_at: Some(next_run_at),
                created_at: now.clone(),
                updated_at: now,
            };
            db::insert_trigger(conn, &trigger)?;
            message = format!("已创建定时触发器「{name}」");
        }
        "update_memory" => {
            let content = payload
                .get("content")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&insight.rationale);
            let scope = payload
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("workflow");
            let scope_key = payload
                .get("scopeKey")
                .and_then(Value::as_str)
                .unwrap_or("");
            let category = payload
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or("司南沉淀");
            let _ = db::upsert_memory_item(
                conn,
                scope,
                scope_key,
                category,
                content,
                vec![insight.id.clone()],
                0.85,
                "active",
            )?;
            if scope == "project" && !scope_key.trim().is_empty() {
                let _ = memory::append_project_memory(
                    workspace_root,
                    scope_key,
                    content,
                    Some(category),
                );
            }
            message = "已将该条经验沉淀至长期记忆库".to_string();
        }
        "create_playbook" => {
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&insight.title)
                .to_string();
            let description = payload
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or(&insight.rationale)
                .to_string();
            let steps: Vec<db::CustomPlaybookStep> = payload
                .get("steps")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .filter(|v: &Vec<db::CustomPlaybookStep>| !v.is_empty())
                .unwrap_or_else(|| {
                    vec![
                        db::CustomPlaybookStep {
                            title: "阶段 1：分析与准备".to_string(),
                            role: "方案梳理".to_string(),
                            prompt_template: String::new(),
                            auto_approve: true,
                            verify_cmd: None,
                            assigned_tool: None,
                            employee_id: None,
                            checklist: Vec::new(),
                            anti_patterns: Vec::new(),
                        },
                        db::CustomPlaybookStep {
                            title: "阶段 2：执行与交付".to_string(),
                            role: "核心实现".to_string(),
                            prompt_template: String::new(),
                            auto_approve: false,
                            verify_cmd: None,
                            assigned_tool: None,
                            employee_id: None,
                            checklist: Vec::new(),
                            anti_patterns: Vec::new(),
                        },
                    ]
                });
            let tags: Vec<String> = payload
                .get("tags")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let input_vars: Vec<db::PlaybookInputVar> = payload
                .get("inputVars")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let checklist: Vec<String> = payload
                .get("checklist")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let anti_patterns: Vec<String> = payload
                .get("antiPatterns")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let source_kind = payload
                .get("sourceKind")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let source_refs: Vec<String> = payload
                .get("sourceRefs")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let now = db::now_string();
            let pb = db::CustomPlaybook {
                id: format!("custom_{}", &uuid::Uuid::new_v4().to_string()[..8]),
                name: name.clone(),
                description,
                steps,
                tags,
                input_vars,
                checklist,
                anti_patterns,
                source_kind,
                source_refs,
                run_count: 0,
                pass_count: 0,
                created_at: now.clone(),
                updated_at: now,
            };
            db::insert_custom_playbook(conn, &pb)?;
            message = format!("已沉淀自定义流水线「{name}」，可在任务工作台「流水线」中一键拉起");
        }
        "evolve_employee" => {
            let employee_id = payload
                .get("employeeId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "建议缺少 employeeId 参数".to_string())?;
            let emp = db::get_employee(conn, employee_id)?
                .ok_or_else(|| format!("数字员工不存在: {employee_id}"))?;
            let skill_name = payload
                .get("skillName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("自动沉淀避坑 SOP")
                .to_string();
            let skill_desc = payload
                .get("skillDescription")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("由司南参谋从历史任务中归纳的技能规范")
                .to_string();
            let skill_instructions = payload
                .get("skillInstructions")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&insight.rationale)
                .to_string();
            let mut skills = emp.skills.clone();
            if let Some(existing) = skills.iter_mut().find(|s| s.name == skill_name) {
                existing.description = skill_desc;
                existing.instructions = skill_instructions;
            } else {
                if skills.len() >= 20 {
                    skills.pop();
                }
                skills.push(db::EmployeeSkill {
                    name: skill_name.clone(),
                    description: skill_desc,
                    instructions: skill_instructions,
                });
            }
            db::update_employee(
                conn,
                &emp.id,
                &db::EmployeeInput {
                    name: emp.name.clone(),
                    handle: emp.handle.clone(),
                    role: Some(emp.role.clone()),
                    avatar_color: Some(emp.avatar_color.clone()),
                    bio: Some(emp.bio.clone()),
                    persona_prompt: Some(emp.persona_prompt.clone()),
                    skills: Some(skills),
                    runtime_mode: Some(emp.runtime_mode.clone()),
                    tool_key: emp.tool_key.clone(),
                    default_work_dir: emp.default_work_dir.clone(),
                    default_verify_cmd: emp.default_verify_cmd.clone(),
                    permission_level: Some(emp.permission_level.clone()),
                    allowed_mcp_tools: Some(emp.allowed_mcp_tools.clone()),
                    profile: None,
                    enabled: Some(emp.enabled),
                },
            )?;
            message = format!(
                "已为数字员工「{}（@{}）」沉淀技能 SOP「{skill_name}」",
                emp.name, emp.handle
            );
        }
        _ => {
            message = "已标记采纳该建议".to_string();
        }
    }

    let resolved = db::resolve_insight(conn, insight_id, "accepted", None)?;
    Ok(ExecuteInsightResult {
        insight: resolved,
        message,
        created_task_id,
    })
}

// ------------------------------------------------------------------ Phase 2: 会议语义提取 & 数据驱动工具智能路由

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MeetingIngestResult {
    pub insights_created: usize,
    pub memories_created: usize,
}

fn strip_frontmatter_for_meeting(raw: &str) -> &str {
    let trimmed = raw.trim_start();
    if let Some(rest) = trimmed.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            return rest[end + 4..].trim_start_matches(['\n', '\r']);
        }
    }
    trimmed
}

fn clean_bullet_line(line: &str) -> String {
    let s = line
        .trim()
        .trim_start_matches(['-', '*', '•', '·', '>'])
        .trim();
    // 去掉常见有序列表前缀，如 "1. " / "2、"
    let mut chars = s.chars().peekable();
    let mut digit_bytes = 0usize;
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            digit_bytes += c.len_utf8();
            chars.next();
        } else {
            break;
        }
    }
    if digit_bytes > 0 {
        let rest = &s[digit_bytes..];
        if let Some(after) = rest
            .strip_prefix('.')
            .or_else(|| rest.strip_prefix('、'))
            .or_else(|| rest.strip_prefix(')'))
        {
            return after.trim().to_string();
        }
    }
    s.to_string()
}

/// 会议纪要语义提取器：从非 `- [ ]` 正文中识别隐性待办、关键决策约定与风险卡点
pub fn ingest_meeting_document(
    conn: &Connection,
    workspace_root: &Path,
    doc: &db::Document,
) -> Result<MeetingIngestResult, String> {
    if doc.doc_type != "meeting" {
        return Ok(MeetingIngestResult::default());
    }
    let Ok(raw) = workspace::read_document(workspace_root, &doc.rel_path) else {
        return Ok(MeetingIngestResult::default());
    };
    let body = strip_frontmatter_for_meeting(&raw);
    let now = db::now_string();

    let recent_tasks = db::search_tasks(conn, None, None, None, 200, 0)
        .map(|p| p.items)
        .unwrap_or_default();
    let existing_titles: Vec<String> = recent_tasks
        .iter()
        .map(|t| t.title.to_lowercase())
        .collect();

    let decision_markers = [
        "决定",
        "确认采用",
        "统一使用",
        "定为",
        "原则上",
        "约定",
        "规范为",
        "最终方案",
    ];
    let risk_markers = ["风险", "阻塞", "延期", "卡点", "隐患", "无法按期"];
    let action_markers = [
        "需要",
        "尽快",
        "负责",
        "跟进",
        "本周完成",
        "下周",
        "待确认",
        "安排",
        "排期",
        "补充",
    ];

    let mut insights_created = 0usize;
    let mut memories_created = 0usize;
    let mut implicit_actions = 0usize;
    let mut decisions = 0usize;
    let mut risks = 0usize;
    let mut in_fence = false;

    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence
            || trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("- [ ]")
            || trimmed.starts_with("- [x]")
            || trimmed.starts_with("- [X]")
            || trimmed.starts_with("* [ ]")
        {
            continue;
        }
        let clean = clean_bullet_line(trimmed);
        let char_len = clean.chars().count();
        if !(6..=160).contains(&char_len) {
            continue;
        }

        // 1. 关键决策/规范 → 待确认长期记忆
        if decisions < 2 && decision_markers.iter().any(|m| clean.contains(m)) {
            let scope_key = doc
                .tags
                .split(',')
                .map(str::trim)
                .find(|s| !s.is_empty())
                .unwrap_or("");
            let content = format!("会议「{}」决策：{}", doc.title, clean);
            if let Ok((_, true)) = db::upsert_memory_item(
                conn,
                "workflow",
                scope_key,
                "会议决策",
                &content,
                vec![doc.id.clone()],
                0.75,
                "pending_confirm",
            ) {
                memories_created += 1;
                decisions += 1;
            }
            continue;
        }

        // 2. 风险/阻塞信号 → 主动告警建议
        if risks < 1 && risk_markers.iter().any(|m| clean.contains(m)) {
            let insight = ProactiveInsight {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "work_rhythm".to_string(),
                severity: "warn".to_string(),
                title: format!("会议风险提醒：{}", short_clip(&clean, 32)),
                rationale: format!(
                    "会议纪要「{}」提及潜在风险或阻塞：{}。建议提前建单跟进或评估缓解方案。",
                    doc.title, clean
                ),
                evidence: vec![InsightEvidence {
                    kind: "meeting".to_string(),
                    label: doc.title.clone(),
                    target_id: doc.rel_path.clone(),
                }],
                action_type: "create_task".to_string(),
                action_payload: json!({
                    "title": format!("跟进风险：{}", short_clip(&clean, 40)),
                    "description": format!("源自会议纪要「{}」风险识别：{}", doc.title, clean),
                    "contextDocIds": [doc.id],
                    "tags": ["风险跟进"],
                    "priority": 2
                }),
                fingerprint: format!(
                    "meeting_risk:{}:{}",
                    doc.id,
                    normalize_title_pattern(&clean)
                ),
                status: "new".to_string(),
                user_feedback: None,
                created_at: now.clone(),
                resolved_at: None,
            };
            if db::upsert_insight_with_cooldown(conn, &insight, INSIGHT_COOLDOWN_DAYS)? {
                insights_created += 1;
                risks += 1;
            }
            continue;
        }

        // 3. 隐性行动项 → 建议一键建待办
        if implicit_actions < 2 && action_markers.iter().any(|m| clean.contains(m)) {
            let needle = clean.to_lowercase();
            let already_tracked = existing_titles
                .iter()
                .any(|t| t.contains(&needle) || needle.contains(t.as_str()));
            if already_tracked {
                continue;
            }
            let insight = ProactiveInsight {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "missing_todo".to_string(),
                severity: "info".to_string(),
                title: format!("识别隐性待办：{}", short_clip(&clean, 32)),
                rationale: format!(
                    "会议纪要「{}」中存在口语化行动承诺（未写复选框）：{}。",
                    doc.title, clean
                ),
                evidence: vec![InsightEvidence {
                    kind: "meeting".to_string(),
                    label: doc.title.clone(),
                    target_id: doc.rel_path.clone(),
                }],
                action_type: "create_task".to_string(),
                action_payload: json!({
                    "title": short_clip(&clean, 50),
                    "description": format!("源自会议纪要「{}」隐性待办提取：{}", doc.title, clean),
                    "contextDocIds": [doc.id],
                    "tags": ["会议待办"],
                    "priority": 1
                }),
                fingerprint: format!(
                    "meeting_implicit:{}:{}",
                    doc.id,
                    normalize_title_pattern(&clean)
                ),
                status: "new".to_string(),
                user_feedback: None,
                created_at: now.clone(),
                resolved_at: None,
            };
            if db::upsert_insight_with_cooldown(conn, &insight, INSIGHT_COOLDOWN_DAYS)? {
                insights_created += 1;
                implicit_actions += 1;
            }
        }
    }

    Ok(MeetingIngestResult {
        insights_created,
        memories_created,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingActionDraft {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub priority: i64,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MeetingDistillResult {
    pub mode: String,
    pub summary: String,
    pub decisions: Vec<String>,
    pub risks: Vec<String>,
    pub action_items: Vec<MeetingActionDraft>,
}

/// 零 Token 规则版会议纪要结构化提炼（未配置云端模型或网络异常时作为回退）
pub fn distill_meeting_rule_based(title: &str, raw: &str) -> MeetingDistillResult {
    let body = strip_frontmatter_for_meeting(raw);
    let decision_markers = [
        "决定",
        "确认采用",
        "统一使用",
        "定为",
        "原则上",
        "约定",
        "规范为",
        "最终方案",
        "达成一致",
    ];
    let risk_markers = ["风险", "阻塞", "延期", "卡点", "隐患", "无法按期"];
    let action_markers = [
        "需要",
        "尽快",
        "负责",
        "跟进",
        "本周完成",
        "下周",
        "待确认",
        "安排",
        "排期",
        "补充",
    ];

    let mut decisions: Vec<String> = Vec::new();
    let mut risks: Vec<String> = Vec::new();
    let mut action_items: Vec<MeetingActionDraft> = Vec::new();
    let mut seen_actions: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut summary_lines: Vec<String> = Vec::new();

    for todo in workspace::extract_todos(raw) {
        let key = todo.text.trim().to_lowercase();
        if !key.is_empty() && seen_actions.insert(key) {
            action_items.push(MeetingActionDraft {
                title: short_clip(&todo.text, 60),
                description: format!("源自会议《{title}》第 {} 行待办项", todo.line),
                priority: 1,
                tags: vec!["会议待办".to_string()],
            });
        }
    }

    let mut in_fence = false;
    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence
            || trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("- [ ]")
            || trimmed.starts_with("- [x]")
            || trimmed.starts_with("- [X]")
            || trimmed.starts_with("* [ ]")
        {
            continue;
        }
        let clean = clean_bullet_line(trimmed);
        let len = clean.chars().count();
        if len < 4 {
            continue;
        }
        if summary_lines.len() < 3 && len <= 120 {
            summary_lines.push(clean.clone());
        }
        if len > 180 {
            continue;
        }
        if decisions.len() < 6 && decision_markers.iter().any(|m| clean.contains(m)) {
            if !decisions.contains(&clean) {
                decisions.push(clean.clone());
            }
            continue;
        }
        if risks.len() < 5 && risk_markers.iter().any(|m| clean.contains(m)) {
            if !risks.contains(&clean) {
                risks.push(clean.clone());
            }
            continue;
        }
        if action_items.len() < 10 && action_markers.iter().any(|m| clean.contains(m)) {
            let key = clean.to_lowercase();
            if seen_actions.insert(key) {
                action_items.push(MeetingActionDraft {
                    title: short_clip(&clean, 60),
                    description: format!("源自会议《{title}》隐性行动项：{clean}"),
                    priority: 1,
                    tags: vec!["会议待办".to_string()],
                });
            }
        }
    }

    let summary = if summary_lines.is_empty() {
        format!(
            "会议《{title}》共识别 {} 条关键决策、{} 条风险与 {} 条行动项。",
            decisions.len(),
            risks.len(),
            action_items.len()
        )
    } else {
        summary_lines.join("；")
    };

    MeetingDistillResult {
        mode: "rule_based".to_string(),
        summary,
        decisions,
        risks,
        action_items,
    }
}

/// 一键结构化提炼会议纪要：优先调用已配置的云端模型，未配置或请求异常时自动回退离线规则引擎
pub async fn distill_meeting_document(
    workspace_root: &Path,
    doc: &db::Document,
) -> Result<MeetingDistillResult, String> {
    let raw = workspace::read_document(workspace_root, &doc.rel_path)?;
    let body = strip_frontmatter_for_meeting(&raw);
    if body.trim().is_empty() {
        return Err("会议纪要正文为空，无法提炼".to_string());
    }

    let cfg = crate::cloud_llm::load_config(workspace_root);
    if cfg.is_chat_ready() {
        let system_prompt = r#"你是 WorkSinan（司南）的会议纪要结构化提炼助手。请阅读以下会议纪要，输出严格合法的纯 JSON 对象，不要包含额外解释：
{
  "summary": "2~3 句简明核心结论摘要",
  "decisions": ["已达成的关键决策、规范或约定（每条一句话，最多 6 条）"],
  "risks": ["提及的阻塞点、延期风险或隐患（每条一句话，最多 5 条）"],
  "actionItems": [
    {
      "title": "可执行任务标题（≤48字）",
      "description": "补充上下文、验收标准或责任人",
      "priority": 1,
      "tags": ["会议待办"]
    }
  ]
}
说明：actionItems 需同时覆盖显式 `- [ ]` 待办和正文中的隐性行动承诺，priority 取值 0（普通）/ 1（高）/ 2（紧急）。"#;
        let user_prompt = format!(
            "会议标题：{}\n标签：{}\n\n正文：\n{}",
            doc.title,
            doc.tags,
            short_clip(body, 12_000)
        );
        if let Ok(Ok(chat)) = tokio::time::timeout(
            std::time::Duration::from_secs(45),
            crate::cloud_llm::chat_json_with_tier(
                &cfg,
                crate::cloud_llm::ModelTier::Fast,
                system_prompt,
                &user_prompt,
            ),
        )
        .await
        {
            let summary = chat
                .value
                .get("summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            let decisions: Vec<String> = chat
                .value
                .get("decisions")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .take(8)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let risks: Vec<String> = chat
                .value
                .get("risks")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .take(6)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let action_items: Vec<MeetingActionDraft> = chat
                .value
                .get("actionItems")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| {
                            serde_json::from_value::<MeetingActionDraft>(v.clone()).ok()
                        })
                        .filter(|a| !a.title.trim().is_empty())
                        .take(12)
                        .map(|mut a| {
                            a.title = a.title.trim().to_string();
                            a.description = a.description.trim().to_string();
                            a.priority = a.priority.clamp(0, 2);
                            if a.tags.is_empty() {
                                a.tags = vec!["会议待办".to_string()];
                            }
                            a
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !summary.is_empty()
                || !decisions.is_empty()
                || !risks.is_empty()
                || !action_items.is_empty()
            {
                return Ok(MeetingDistillResult {
                    mode: "cloud_llm".to_string(),
                    summary,
                    decisions,
                    risks,
                    action_items,
                });
            }
        }
    }

    Ok(distill_meeting_rule_based(&doc.title, &raw))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolRecommendation {
    pub tool_key: String,
    pub tool_name: String,
    pub score: f64,
    pub pass_rate: f64,
    pub avg_exec_seconds: f64,
    pub sample_count: i64,
    pub scope_label: String,
    pub reason: String,
}

struct ToolPerf {
    total: i64,
    passed: i64,
    total_exec_secs: f64,
    timed_runs: i64,
}

fn score_tool_perf(perf: &ToolPerf) -> (f64, f64, f64) {
    let pass_rate = if perf.total > 0 {
        perf.passed as f64 / perf.total as f64
    } else {
        0.0
    };
    let avg_exec = if perf.timed_runs > 0 {
        perf.total_exec_secs / perf.timed_runs as f64
    } else {
        120.0
    };
    // 综合分：通过率占 75 分 + 速度奖励最高 15 分 + 样本置信度最高 10 分
    let speed_bonus = (15.0 * (1.0 / (1.0 + avg_exec / 180.0))).clamp(0.0, 15.0);
    let sample_bonus = ((perf.total as f64).min(10.0) / 10.0) * 10.0;
    let score = pass_rate * 75.0 + speed_bonus + sample_bonus;
    (score, pass_rate, avg_exec)
}

/// 基于近 60 天历史任务通过率与执行耗时，按「同目录 → 同标签 → 全局」三层回退推荐最优可用 CLI 工具
pub fn recommend_tool_for_task(
    conn: &Connection,
    ordered_cli_tools: &[(String, crate::config::ToolDef)],
    work_dir: Option<&str>,
    tags: &[String],
) -> Option<ToolRecommendation> {
    let available: Vec<&(String, crate::config::ToolDef)> = ordered_cli_tools
        .iter()
        .filter(|(key, tool)| {
            tool.mode == "cli"
                && db::evaluate_quota(conn, key, tool)
                    .map(|q| q.level != "exceeded")
                    .unwrap_or(true)
        })
        .collect();
    if available.is_empty() {
        return None;
    }

    let since_60d = (Local::now() - Duration::days(60))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let available_keys: std::collections::HashSet<&str> =
        available.iter().map(|(k, _)| k.as_str()).collect();
    let wd_norm = work_dir
        .map(|w| w.trim().replace('\\', "/"))
        .filter(|w| !w.is_empty());
    let tag_set: std::collections::HashSet<String> = tags
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();

    let mut dir_stats: HashMap<String, ToolPerf> = HashMap::new();
    let mut tag_stats: HashMap<String, ToolPerf> = HashMap::new();
    let mut global_stats: HashMap<String, ToolPerf> = HashMap::new();

    if let Ok(mut stmt) = conn.prepare(
        "SELECT t.assigned_tool, t.status, COALESCE(t.work_dir, ''), COALESCE(t.tags, '[]'),
                (SELECT AVG(CASE
                    WHEN r.started_at IS NOT NULL AND r.finished_at IS NOT NULL
                    THEN MAX(1.0, (julianday(r.finished_at) - julianday(r.started_at)) * 86400.0)
                    ELSE NULL END)
                 FROM task_runs r WHERE r.task_id = t.id AND r.mode = 'cli')
         FROM tasks t
         WHERE t.assigned_tool IS NOT NULL
           AND t.status IN ('done', 'failed')
           AND t.updated_at >= ?1",
    ) {
        if let Ok(rows) = stmt.query_map(params![since_60d], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<f64>>(4)?,
            ))
        }) {
            for row in rows.flatten() {
                let (tool_key, status, row_wd, row_tags_json, avg_secs) = row;
                if !available_keys.contains(tool_key.as_str()) {
                    continue;
                }
                let passed = i64::from(status == "done");
                let update_bucket = |map: &mut HashMap<String, ToolPerf>| {
                    let entry = map.entry(tool_key.clone()).or_insert(ToolPerf {
                        total: 0,
                        passed: 0,
                        total_exec_secs: 0.0,
                        timed_runs: 0,
                    });
                    entry.total += 1;
                    entry.passed += passed;
                    if let Some(secs) = avg_secs {
                        entry.total_exec_secs += secs;
                        entry.timed_runs += 1;
                    }
                };
                update_bucket(&mut global_stats);
                if let Some(ref target_wd) = wd_norm {
                    if row_wd.trim().replace('\\', "/") == *target_wd {
                        update_bucket(&mut dir_stats);
                    }
                }
                if !tag_set.is_empty() {
                    if let Ok(row_tags) = serde_json::from_str::<Vec<String>>(&row_tags_json) {
                        if row_tags
                            .iter()
                            .any(|t| tag_set.contains(&t.trim().to_lowercase()))
                        {
                            update_bucket(&mut tag_stats);
                        }
                    }
                }
            }
        }
    }

    let pick_from = |bucket: &HashMap<String, ToolPerf>,
                     label: &str|
     -> Option<ToolRecommendation> {
        let total_samples: i64 = bucket.values().map(|p| p.total).sum();
        if total_samples < 2 {
            return None;
        }
        let mut best: Option<ToolRecommendation> = None;
        for (key, tool) in &available {
            let Some(perf) = bucket.get(key.as_str()) else {
                continue;
            };
            if perf.total == 0 {
                continue;
            }
            let (score, pass_rate, avg_exec) = score_tool_perf(perf);
            let better = best.as_ref().map(|b| score > b.score).unwrap_or(true);
            if better {
                let pct = (pass_rate * 100.0).round() as i64;
                let secs = avg_exec.round() as i64;
                best = Some(ToolRecommendation {
                    tool_key: key.clone(),
                    tool_name: tool.name.clone(),
                    score,
                    pass_rate,
                    avg_exec_seconds: avg_exec,
                    sample_count: perf.total,
                    scope_label: label.to_string(),
                    reason: format!("{label} {} 次任务通过率 {pct}%，均耗时 {secs}s", perf.total),
                });
            }
        }
        best
    };

    if let Some(rec) = pick_from(&dir_stats, "同目录") {
        return Some(rec);
    }
    if let Some(rec) = pick_from(&tag_stats, "同标签") {
        return Some(rec);
    }
    if let Some(rec) = pick_from(&global_stats, "近 60 天全局") {
        return Some(rec);
    }

    let (key, tool) = available[0];
    Some(ToolRecommendation {
        tool_key: key.clone(),
        tool_name: tool.name.clone(),
        score: 0.0,
        pass_rate: 0.0,
        avg_exec_seconds: 0.0,
        sample_count: 0,
        scope_label: "默认".to_string(),
        reason: "暂无历史执行样本，默认推荐首个额度可用 CLI 工具".to_string(),
    })
}

// ------------------------------------------------------------------ Phase 3: 云端大模型直接认知复盘 & 增量语义向量索引

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudReflectionResult {
    pub insights_created: usize,
    pub memories_created: usize,
    pub total_tokens: i64,
    pub model: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingSyncResult {
    pub newly_indexed: usize,
    pub skipped_unchanged: usize,
    pub total_indexed: usize,
    pub total_docs: usize,
    pub model: String,
}

fn content_hash_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// 构造云端认知复盘所需增量工作上下文（不持有锁，便于在异步网络请求前一次性收集）
pub fn collect_cloud_reflection_prompt(
    conn: &Connection,
    workspace_root: &Path,
) -> Result<(String, String), String> {
    let cursor = db::latest_reflection_cursor(conn, "cloud_reflect")?.unwrap_or_else(|| {
        (Local::now() - Duration::days(7))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
    });
    let docs = db::list_documents(conn, None).unwrap_or_default();
    let recent_docs: Vec<_> = docs
        .into_iter()
        .filter(|d| d.updated_at >= cursor)
        .take(15)
        .collect();
    let recent_tasks = db::search_tasks(conn, None, None, None, 50, 0)?.items;
    let changed_tasks: Vec<_> = recent_tasks
        .into_iter()
        .filter(|t| t.updated_at >= cursor)
        .take(25)
        .collect();
    let dismissed = db::list_recent_dismissed_feedback(conn, 10).unwrap_or_default();
    let active_memories = db::list_memory_items(conn, None, Some("active"), 15).unwrap_or_default();
    let user_profile = memory::read_user_profile_for_context(workspace_root);

    let mut user_prompt = String::new();
    user_prompt.push_str(&format!("分析时间窗口：{cursor} 至今\n\n"));
    if !user_profile.is_empty() {
        user_prompt.push_str("## 个人工作画像\n");
        user_prompt.push_str(&short_clip(&user_profile, 800));
        user_prompt.push_str("\n\n");
    }
    if !active_memories.is_empty() {
        user_prompt.push_str("## 已有长期记忆（避免重复提炼）\n");
        for m in &active_memories {
            user_prompt.push_str(&format!(
                "- [{}] {}\n",
                m.category,
                short_clip(&m.content, 80)
            ));
        }
        user_prompt.push('\n');
    }
    user_prompt.push_str("## 近期会议与知识库文档\n");
    if recent_docs.is_empty() {
        user_prompt.push_str("（无新增文档）\n");
    } else {
        for doc in &recent_docs {
            if !crate::projects::allowed_doc(conn, None, &doc.id)? {
                continue;
            }
            let excerpt = short_clip(&crate::knowledge::view(conn, &doc.id)?.usable(), 320);
            if excerpt.is_empty() {
                continue;
            }
            user_prompt.push_str(&format!(
                "- [{}] {}（{}，标签：{}）：{}\n",
                doc.doc_type, doc.title, doc.rel_path, doc.tags, excerpt
            ));
        }
    }
    user_prompt.push_str("\n## 近期任务与执行结果\n");
    if changed_tasks.is_empty() {
        user_prompt.push_str("（无任务变更）\n");
    } else {
        for t in &changed_tasks {
            let note = t
                .review_note
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| format!(" | 备注: {}", short_clip(s, 70)))
                .unwrap_or_default();
            user_prompt.push_str(&format!(
                "- [{}] {}（工具:{}, 重试:{}, 标签:{}）{}\n",
                t.status,
                t.title,
                t.assigned_tool.as_deref().unwrap_or("未指定"),
                t.retry_count,
                t.tags.join("/"),
                note
            ));
        }
    }
    if !dismissed.is_empty() {
        user_prompt.push_str("\n## 用户曾忽略或纠正的建议（负约束，请勿再提同类）\n");
        for (title, reason) in dismissed {
            user_prompt.push_str(&format!("- {}（{}）\n", title, reason));
        }
    }

    Ok((cursor, user_prompt))
}

/// 调用用户自行配置的云端 OpenAI 兼容模型，直接完成增量认知复盘并落库建议与记忆提案
pub async fn run_cloud_reflection(
    db_handle: std::sync::Arc<std::sync::Mutex<Connection>>,
    workspace_root: &Path,
    cfg: &crate::cloud_llm::CloudLlmConfig,
) -> Result<CloudReflectionResult, String> {
    let (cursor, user_prompt) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        collect_cloud_reflection_prompt(&conn, workspace_root)?
    };

    let system_prompt = r#"你是 WorkSinan（司南）的个人工作参谋。请基于用户的增量会议、知识库与任务记录，提炼 2~5 条真正有价值的改进建议（insights）与值得长期记住的工作偏好/规范/避坑经验（memories）。
必须严格输出纯 JSON 对象，不要包含额外解释，结构如下：
{
  "insights": [
    {
      "kind": "missing_todo | task_optimize | tool_routing | playbook_suggest | employee_evolve | knowledge_conflict | work_rhythm",
      "severity": "info | warn | high",
      "title": "简明建议标题（≤32字）",
      "rationale": "具体原因与可落地建议",
      "actionType": "create_task | create_trigger | create_playbook | evolve_employee | update_memory | none",
      "actionPayload": {}
    }
  ],
  "memories": [
    {
      "scope": "user_profile | project | workflow | tool_routing",
      "scopeKey": "适用目录或标签，可为空",
      "category": "分类标签",
      "content": "一句清晰可复用的长期规则或偏好",
      "confidence": 0.8
    }
  ]
}
说明：若发现用户经常重复执行多步骤同类工作，可输出 actionType="create_playbook"，并在 actionPayload 中提供 {"name", "description", "steps": [{"title", "role", "promptTemplate", "autoApprove"}], "tags": []}。"#;

    let reasoning_model = cfg
        .model_for_tier(crate::cloud_llm::ModelTier::Reasoning)
        .to_string();
    let chat = crate::cloud_llm::chat_json_with_tier(
        cfg,
        crate::cloud_llm::ModelTier::Reasoning,
        system_prompt,
        &user_prompt,
    )
    .await?;
    let insights: Vec<IncomingInsight> = chat
        .value
        .get("insights")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let memories: Vec<IncomingMemoryProposal> = chat
        .value
        .get("memories")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();

    let now = db::now_string();
    let (ins_cnt, mem_cnt) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        let res = submit_advisor_payload(&conn, insights, memories)?;
        let summary = format!(
            "云端模型（{}）复盘完成（{cursor} 至今）：新增 {} 条建议、{} 条待确认记忆，消耗 {} tokens",
            reasoning_model, res.0, res.1, chat.total_tokens
        );
        let _ = db::record_reflection_run(
            &conn,
            "cloud_reflect",
            &now,
            chat.total_tokens,
            res.0 as i64,
            res.1 as i64,
            "done",
            &summary,
        );
        res
    };

    Ok(CloudReflectionResult {
        insights_created: ins_cnt,
        memories_created: mem_cnt,
        total_tokens: chat.total_tokens,
        model: reasoning_model.clone(),
        summary: format!(
            "云端复盘完成（{}）：新增 {ins_cnt} 条优化建议、{mem_cnt} 条待确认记忆",
            reasoning_model
        ),
    })
}

#[derive(Debug, Clone)]
struct MarkdownChunk {
    heading: String,
    excerpt: String,
    embed_text: String,
}

const MAX_CHUNK_CHARS: usize = 1200;
const MAX_CHUNKS_PER_DOC: usize = 24;

/// 按 Markdown 章节标题与段落边界切分长文档，确保万字文档与长 PDF 后半部分同样可被语义向量召回
fn chunk_markdown_for_embedding(title: &str, tags: &str, body: &str) -> Vec<MarkdownChunk> {
    let mut chunks: Vec<MarkdownChunk> = Vec::new();
    let mut current_heading = String::new();
    let mut buf = String::new();

    let flush = |chunks: &mut Vec<MarkdownChunk>, heading: &str, buf: &mut String| {
        let text = buf.trim().to_string();
        buf.clear();
        if text.is_empty() || chunks.len() >= MAX_CHUNKS_PER_DOC {
            return;
        }
        let excerpt = short_clip(&text.replace('\n', " "), 180);
        let embed_text = if heading.is_empty() {
            format!("{title}\n标签：{tags}\n{text}")
        } else {
            format!("{title} · {heading}\n标签：{tags}\n{text}")
        };
        chunks.push(MarkdownChunk {
            heading: heading.to_string(),
            excerpt,
            embed_text,
        });
    };

    for raw_line in body.lines() {
        if chunks.len() >= MAX_CHUNKS_PER_DOC {
            break;
        }
        let trimmed = raw_line.trim();
        if trimmed.starts_with('#') {
            let hashes = trimmed.chars().take_while(|&c| c == '#').count();
            if (1..=3).contains(&hashes) {
                let heading_text = trimmed[hashes..].trim();
                if !heading_text.is_empty() {
                    if !buf.trim().is_empty() {
                        flush(&mut chunks, &current_heading, &mut buf);
                    }
                    current_heading = short_clip(heading_text, 60);
                    continue;
                }
            }
        }
        let next_len = buf.chars().count() + raw_line.chars().count() + 1;
        if next_len > MAX_CHUNK_CHARS && !buf.trim().is_empty() {
            flush(&mut chunks, &current_heading, &mut buf);
        }
        if raw_line.chars().count() > MAX_CHUNK_CHARS {
            let mut slice_start = 0usize;
            let chars: Vec<char> = raw_line.chars().collect();
            while slice_start < chars.len() && chunks.len() < MAX_CHUNKS_PER_DOC {
                let end = (slice_start + MAX_CHUNK_CHARS).min(chars.len());
                let part: String = chars[slice_start..end].iter().collect();
                buf.push_str(&part);
                flush(&mut chunks, &current_heading, &mut buf);
                slice_start = end;
            }
        } else {
            if !buf.is_empty() {
                buf.push('\n');
            }
            buf.push_str(raw_line);
        }
    }
    if !buf.trim().is_empty() && chunks.len() < MAX_CHUNKS_PER_DOC {
        flush(&mut chunks, &current_heading, &mut buf);
    }
    if chunks.is_empty() {
        let fallback = format!("{title}\n标签：{tags}");
        chunks.push(MarkdownChunk {
            heading: String::new(),
            excerpt: short_clip(title, 120),
            embed_text: fallback,
        });
    }
    chunks
}

/// 增量构建所有知识库与会议文档的云端分段切片语义向量索引（内容未变自动跳过）
pub async fn sync_doc_embeddings(
    db_handle: std::sync::Arc<std::sync::Mutex<Connection>>,
    _workspace_root: &Path,
    cfg: &crate::cloud_llm::CloudLlmConfig,
) -> Result<EmbeddingSyncResult, String> {
    if !cfg.is_embedding_ready() {
        return Err("请先在系统设置中配置云端向量模型名称与访问密钥".to_string());
    }
    let model = cfg.embedding_model.trim().to_string();
    let docs = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        db::list_documents(&conn, None)?
    };
    let total_docs = docs.len();
    let mut pending: Vec<(String, String, Vec<MarkdownChunk>)> = Vec::new();
    let mut skipped_unchanged = 0usize;

    for doc in docs {
        let body = {
            let c = db_handle.lock().map_err(|_| "数据库不可用")?;
            if !crate::projects::allowed_doc(&c, None, &doc.id)? {
                continue;
            }
            let body = crate::knowledge::view(&c, &doc.id)?.usable();
            if body.is_empty() {
                continue;
            }
            short_clip(&body, 40_000)
        };
        let hash_source = format!("v2-chunk:{}\n标签：{}\n{}", doc.title, doc.tags, body);
        let hash = content_hash_hex(&hash_source);
        let existing_hash = {
            let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
            db::get_doc_embedding_hash(&conn, &doc.id, &model)?
        };
        if existing_hash.as_deref() == Some(hash.as_str()) {
            skipped_unchanged += 1;
        } else {
            let chunks = chunk_markdown_for_embedding(&doc.title, &doc.tags, &body);
            pending.push((doc.id, hash, chunks));
        }
    }

    let mut newly_indexed = 0usize;
    for (doc_id, hash, chunks) in pending {
        let mut chunk_records: Vec<db::DocChunkRecord> = Vec::with_capacity(chunks.len());
        for batch in chunks.chunks(8) {
            let inputs: Vec<String> = batch.iter().map(|c| c.embed_text.clone()).collect();
            let vectors = crate::cloud_llm::embed_texts(cfg, &inputs).await?;
            for (c, vec) in batch.iter().zip(vectors) {
                chunk_records.push(db::DocChunkRecord {
                    heading: c.heading.clone(),
                    excerpt: c.excerpt.clone(),
                    vector: vec,
                });
            }
        }
        if let Some(first) = chunk_records.first() {
            let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
            let Some(d) = db::get_document_by_id(&conn, &doc_id)? else {
                continue;
            };
            let now = short_clip(&crate::knowledge::view(&conn, &doc_id)?.usable(), 40000);
            if !crate::projects::allowed_doc(&conn, None, &doc_id)?
                || hash
                    != content_hash_hex(&format!("v2-chunk:{}\n标签：{}\n{}", d.title, d.tags, now))
            {
                continue;
            }
            db::replace_doc_embedding_chunks(&conn, &doc_id, &model, &chunk_records)?;
            db::upsert_doc_embedding(&conn, &doc_id, &model, &hash, &first.vector)?;
            newly_indexed += 1;
        }
    }

    // 顺带增量同步 active 记忆条目向量（失败不影响文档向量同步主流程）
    let _ = sync_memory_embeddings(db_handle.clone(), cfg).await;

    let status = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        db::embedding_index_status(&conn, &model)?
    };
    Ok(EmbeddingSyncResult {
        newly_indexed,
        skipped_unchanged,
        total_indexed: status.indexed_docs,
        total_docs,
        model,
    })
}

/// 增量同步 active 记忆条目的语义向量，供任务上下文混合记忆召回使用
pub async fn sync_memory_embeddings(
    db_handle: std::sync::Arc<std::sync::Mutex<Connection>>,
    cfg: &crate::cloud_llm::CloudLlmConfig,
) -> Result<usize, String> {
    if !cfg.is_embedding_ready() {
        return Ok(0);
    }
    let model = cfg.embedding_model.trim().to_string();
    let memories = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        db::list_memory_items(&conn, None, Some("active"), 200)?
    };
    let mut pending: Vec<(String, String, String)> = Vec::new();
    for mem in memories {
        let embed_text = format!("{} {} {}", mem.category, mem.scope_key, mem.content);
        let hash = content_hash_hex(&embed_text);
        let existing = {
            let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
            db::get_memory_embedding_hash(&conn, &mem.id, &model)?
        };
        if existing.as_deref() != Some(hash.as_str()) {
            pending.push((mem.id, hash, short_clip(&embed_text, 1000)));
        }
    }
    let mut synced = 0usize;
    for batch in pending.chunks(8) {
        let inputs: Vec<String> = batch.iter().map(|(_, _, text)| text.clone()).collect();
        let vectors = crate::cloud_llm::embed_texts(cfg, &inputs).await?;
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        for ((mem_id, hash, _), vec) in batch.iter().zip(vectors) {
            db::upsert_memory_embedding(&conn, mem_id, &model, hash, &vec)?;
            synced += 1;
        }
    }
    Ok(synced)
}

/// 尝试为单条查询文本生成云端语义向量；未配置 Embedding 或网络超时/异常时静默返回 `None`，
/// 调用方自动回退为纯 FTS5 检索，确保任务派发、群聊回复与 MCP 检索绝不被云端接口阻塞。
pub async fn try_embed_query(workspace_root: &Path, query: &str) -> Option<(String, Vec<f32>)> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cfg = crate::cloud_llm::load_config(workspace_root);
    if !cfg.is_embedding_ready() {
        return None;
    }
    let model = cfg.embedding_model.trim().to_string();
    let clipped: String = trimmed.chars().take(1200).collect();
    let res = tokio::time::timeout(
        std::time::Duration::from_secs(6),
        crate::cloud_llm::embed_texts(&cfg, &[clipped]),
    )
    .await
    .ok()?
    .ok()?;
    let vec = res.into_iter().next()?;
    if vec.is_empty() {
        None
    } else {
        Some((model, vec))
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoMaintenanceOutcome {
    pub rule_scan_ran: bool,
    pub insights_created: usize,
    pub memory_consolidate_ran: bool,
    pub merged_memories: usize,
    pub archived_memories: usize,
}

fn cursor_is_due(cursor: Option<&str>, interval_hours: i64) -> bool {
    let Some(raw) = cursor.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let cutoff = (Local::now() - Duration::hours(interval_hours.max(1)))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    raw <= cutoff.as_str()
}

/// 供主动工作引擎后台低频调用：按间隔自动运行零 Token 规则体检与记忆库合并治理，
/// 借助 `reflection_runs` 持久化游标，重启应用也不会重复刷屏。
pub fn run_scheduled_maintenance(
    conn: &Connection,
    workspace_root: &Path,
    rule_scan_interval_hours: i64,
    consolidate_interval_hours: i64,
) -> Result<AutoMaintenanceOutcome, String> {
    let mut outcome = AutoMaintenanceOutcome::default();

    let last_rule = db::latest_reflection_cursor(conn, "rule_scan")?;
    if cursor_is_due(last_rule.as_deref(), rule_scan_interval_hours) {
        let scan = run_rule_probes(conn, workspace_root)?;
        outcome.rule_scan_ran = true;
        outcome.insights_created = scan.insights_created;
    }

    let last_consolidate = db::latest_reflection_cursor(conn, "memory_consolidate")?;
    if cursor_is_due(last_consolidate.as_deref(), consolidate_interval_hours) {
        let cons = db::consolidate_memories(conn)?;
        let now = db::now_string();
        let summary = format!(
            "定时记忆治理完成：合并冗余 {} 条，归档陈旧 {} 条，当前有效 {} 条",
            cons.merged_count, cons.archived_stale_count, cons.active_remaining
        );
        let _ = db::record_reflection_run(
            conn,
            "memory_consolidate",
            &now,
            0,
            0,
            (cons.merged_count + cons.archived_stale_count) as i64,
            "done",
            &summary,
        );
        outcome.memory_consolidate_ran = true;
        outcome.merged_memories = cons.merged_count;
        outcome.archived_memories = cons.archived_stale_count;
    }

    Ok(outcome)
}

/// 检查是否满足自动云端深度复盘条件：距上次复盘 >= interval_hours 且期间变更任务 >= min_updated_tasks
fn should_auto_cloud_reflect(
    conn: &Connection,
    interval_hours: i64,
    min_updated_tasks: i64,
) -> bool {
    let last = db::latest_reflection_cursor(conn, "cloud_reflect")
        .ok()
        .flatten();
    if !cursor_is_due(last.as_deref(), interval_hours) {
        return false;
    }
    let since = last.unwrap_or_else(|| {
        (Local::now() - Duration::days(7))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
    });
    let changed_tasks: i64 = conn
        .query_row(
            "SELECT COUNT(1) FROM tasks WHERE updated_at >= ?1",
            params![since],
            |row| row.get(0),
        )
        .unwrap_or(0);
    changed_tasks >= min_updated_tasks
}

struct InFlightGuard(&'static std::sync::atomic::AtomicBool);

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

fn try_acquire_in_flight(flag: &'static std::sync::atomic::AtomicBool) -> Option<InFlightGuard> {
    flag.compare_exchange(
        false,
        true,
        std::sync::atomic::Ordering::AcqRel,
        std::sync::atomic::Ordering::Acquire,
    )
    .ok()
    .map(|_| InFlightGuard(flag))
}

static AUTO_REFLECT_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static AUTO_EMBED_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 低频自动云端深度复盘：已配置云端模型、距上次 >= 24h 且期间至少 5 个任务有更新时自动执行
pub async fn maybe_run_auto_cloud_reflection(
    db_handle: std::sync::Arc<std::sync::Mutex<Connection>>,
    workspace_root: &Path,
) -> Option<CloudReflectionResult> {
    let _guard = try_acquire_in_flight(&AUTO_REFLECT_IN_FLIGHT)?;
    let cfg = crate::cloud_llm::load_config(workspace_root);
    if !cfg.is_chat_ready() {
        return None;
    }
    let due = {
        let Ok(conn) = db_handle.lock() else {
            return None;
        };
        should_auto_cloud_reflect(&conn, 24, 5)
    };
    if !due {
        return None;
    }
    run_cloud_reflection(db_handle, workspace_root, &cfg)
        .await
        .ok()
}

/// 检查是否需要后台自动增量同步文档与记忆语义向量：
/// 1) 存在未索引文档时，距上次同步 >= unindexed_interval_hours 即触发；
/// 2) 全部已索引但存在文档或活跃记忆时，距上次同步 >= refresh_interval_hours 触发定期增量刷新（捕获内容变更与新记忆）。
fn should_auto_sync_embeddings(
    conn: &Connection,
    model: &str,
    unindexed_interval_hours: i64,
    refresh_interval_hours: i64,
) -> bool {
    let last = db::latest_reflection_cursor(conn, "embedding_sync")
        .ok()
        .flatten();
    let status = db::embedding_index_status(conn, model).ok();
    let total_docs = status.as_ref().map_or(0, |s| s.total_docs);
    let indexed_docs = status.as_ref().map_or(0, |s| s.indexed_docs);
    if total_docs > 0 && indexed_docs < total_docs {
        return cursor_is_due(last.as_deref(), unindexed_interval_hours);
    }
    let active_memories: i64 = conn
        .query_row(
            "SELECT COUNT(1) FROM memory_items WHERE status = 'active'",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    if total_docs == 0 && active_memories == 0 {
        return false;
    }
    cursor_is_due(last.as_deref(), refresh_interval_hours)
}

/// 后台自动增量语义向量同步：已配置向量模型且满足冷却条件时静默执行，并写入游标防重复调用
pub async fn maybe_run_auto_embedding_sync(
    db_handle: std::sync::Arc<std::sync::Mutex<Connection>>,
    workspace_root: &Path,
) -> Option<EmbeddingSyncResult> {
    let _guard = try_acquire_in_flight(&AUTO_EMBED_IN_FLIGHT)?;
    let cfg = crate::cloud_llm::load_config(workspace_root);
    if !cfg.is_embedding_ready() {
        return None;
    }
    let due = {
        let Ok(conn) = db_handle.lock() else {
            return None;
        };
        should_auto_sync_embeddings(&conn, &cfg.embedding_model, 1, 6)
    };
    if !due {
        return None;
    }
    let res = sync_doc_embeddings(db_handle.clone(), workspace_root, &cfg)
        .await
        .ok()?;
    if let Ok(conn) = db_handle.lock() {
        let now = db::now_string();
        let summary = format!(
            "自动向量同步：新增 {} 篇，跳过 {} 篇，已索引 {}/{}（{}）",
            res.newly_indexed, res.skipped_unchanged, res.total_indexed, res.total_docs, res.model
        );
        let _ = db::record_reflection_run(
            &conn,
            "embedding_sync",
            &now,
            res.total_docs as i64,
            0,
            res.newly_indexed as i64,
            "done",
            &summary,
        );
    }
    Some(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rule_probes_detect_missing_meeting_todo_and_execute_action() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("data/meetings")).unwrap();
        fs::write(
            root.join("data/meetings/sync.md"),
            "---\ntitle: 周一产品同步会\n---\n\n- [ ] 补齐发票核销导出接口单测\n",
        )
        .unwrap();

        let conn = db::init(&root.join("data/test.db")).unwrap();
        workspace::sync_documents(&conn, root).unwrap();

        let scan = run_rule_probes(&conn, root).unwrap();
        assert_eq!(scan.insights_created, 1);

        let insights = db::list_insights(&conn, Some("new"), 10).unwrap();
        assert_eq!(insights.len(), 1);
        assert_eq!(insights[0].kind, "missing_todo");
        assert_eq!(insights[0].action_type, "create_task");

        // 采纳建议自动建待办
        let exec = execute_insight_action(&conn, root, &insights[0].id).unwrap();
        assert!(exec.created_task_id.is_some());
        assert_eq!(exec.insight.status, "accepted");

        let task = db::get_task(&conn, exec.created_task_id.as_deref().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(task.title, "补齐发票核销导出接口单测");
        assert_eq!(task.tags, vec!["会议待办".to_string()]);
    }

    #[test]
    fn meeting_semantic_ingest_extracts_decisions_risks_and_implicit_todos() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("data/meetings")).unwrap();
        fs::write(
            root.join("data/meetings/arch.md"),
            "---\ntitle: 财务模块架构评审\ntags: [ERP, 财务]\n---\n\n\
             - 确认采用 Decimal 类型统一处理所有发票金额字段\n\
             - 第三方开票接口存在高峰期超时风险\n\
             - 小王本周完成对账脚本压测并补充报告\n",
        )
        .unwrap();

        let conn = db::init(&root.join("data/test.db")).unwrap();
        let docs = workspace::sync_documents(&conn, root).unwrap();
        let res = ingest_meeting_document(&conn, root, &docs[0]).unwrap();
        assert_eq!(res.memories_created, 1, "应提取 1 条会议决策记忆");
        assert_eq!(res.insights_created, 2, "应提取 1 条风险与 1 条隐性待办");

        let mems = db::list_memory_items(&conn, None, Some("pending_confirm"), 10).unwrap();
        assert_eq!(mems.len(), 1);
        assert!(mems[0].content.contains("Decimal"));
    }

    #[test]
    fn recommend_tool_prefers_higher_pass_rate_in_same_work_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = db::init(&root.join("data/test.db")).unwrap();
        let bundle = crate::config::load_config(root).unwrap();
        let cli_tools: Vec<(String, crate::config::ToolDef)> =
            crate::config::ordered_tool_keys(&bundle.tools.tools)
                .into_iter()
                .filter_map(|k| {
                    bundle
                        .tools
                        .tools
                        .get(&k)
                        .filter(|t| t.mode == "cli")
                        .map(|t| (k, t.clone()))
                })
                .collect();

        for i in 0..3 {
            let mut t = Task::new(
                format!("成功任务 {i}"),
                String::new(),
                Some("claude_cli".to_string()),
                false,
                vec![],
            );
            t.status = "done".to_string();
            t.work_dir = Some("/tmp/erp-repo".to_string());
            db::insert_task(&conn, &t).unwrap();
        }
        for i in 0..2 {
            let mut t = Task::new(
                format!("失败任务 {i}"),
                String::new(),
                Some("codex_cli".to_string()),
                false,
                vec![],
            );
            t.status = "failed".to_string();
            t.work_dir = Some("/tmp/erp-repo".to_string());
            db::insert_task(&conn, &t).unwrap();
        }

        let rec = recommend_tool_for_task(&conn, &cli_tools, Some("/tmp/erp-repo"), &[])
            .expect("应返回推荐工具");
        assert_eq!(rec.tool_key, "claude_cli");
        assert_eq!(rec.scope_label, "同目录");
        assert_eq!(rec.sample_count, 3);
    }

    #[test]
    fn consolidate_memories_merges_redundant_entries() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("mem.db")).unwrap();

        db::upsert_memory_item(
            &conn,
            "workflow",
            "ERP",
            "规范",
            "金额统一使用 Decimal 保留两位小数",
            vec![],
            0.9,
            "active",
        )
        .unwrap();
        db::upsert_memory_item(
            &conn,
            "workflow",
            "ERP",
            "规范",
            "金额统一使用 Decimal 保留两位小数，禁止浮点",
            vec![],
            0.7,
            "active",
        )
        .unwrap();

        let res = db::consolidate_memories(&conn).unwrap();
        assert_eq!(res.merged_count, 1);
        assert_eq!(res.active_remaining, 1);
    }

    #[test]
    fn scheduled_maintenance_runs_once_and_respects_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("data/meetings")).unwrap();
        fs::write(
            root.join("data/meetings/daily.md"),
            "---\ntitle: 每日站会\n---\n\n- [ ] 补齐支付回调重试单测\n",
        )
        .unwrap();

        let conn = db::init(&root.join("data/maint.db")).unwrap();
        workspace::sync_documents(&conn, root).unwrap();

        let first = run_scheduled_maintenance(&conn, root, 6, 24).unwrap();
        assert!(first.rule_scan_ran);
        assert_eq!(first.insights_created, 1);
        assert!(first.memory_consolidate_ran);

        // 冷却期内再次调用不应重复执行
        let second = run_scheduled_maintenance(&conn, root, 6, 24).unwrap();
        assert!(!second.rule_scan_ran);
        assert!(!second.memory_consolidate_ran);
    }

    #[test]
    fn distill_meeting_rule_based_extracts_summary_decisions_risks_and_actions() {
        let raw = "---\ntitle: 研发周会\n---\n\n\
- 确认采用 SQLite FTS5 + 向量混合检索作为默认方案\n\
- 第三方向量接口高峰期存在超时风险\n\
- [ ] 补齐前端搜索防抖与空态测试\n\
- 小李下周负责完成日志归档压测\n";
        let res = distill_meeting_rule_based("研发周会", raw);
        assert_eq!(res.mode, "rule_based");
        assert!(!res.summary.is_empty());
        assert_eq!(res.decisions.len(), 1);
        assert!(res.decisions[0].contains("混合检索"));
        assert_eq!(res.risks.len(), 1);
        assert!(res.risks[0].contains("超时风险"));
        assert_eq!(res.action_items.len(), 2);
    }

    #[test]
    fn chunk_markdown_splits_long_doc_by_headings() {
        let long_para = "这是一段用于测试长文档分段切片向量检索的详细业务规范说明。".repeat(40);
        let body = format!(
            "# 第一章 背景\n{long_para}\n\n## 第二章 发票冲销回滚\n冲销失败时必须按幂等键重试并记录审计日志。\n"
        );
        let chunks = chunk_markdown_for_embedding("ERP 规范", "ERP", &body);
        assert!(chunks.len() >= 2, "长文档应按章节切分为多个切片");
        assert!(chunks
            .iter()
            .any(|c| c.heading.contains("发票冲销回滚") && c.embed_text.contains("幂等键")));
    }

    #[test]
    fn employee_evolution_probe_and_execute_appends_skill_sop() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = db::init(&root.join("evo_emp.db")).unwrap();
        let seeded = db::seed_default_employees(&conn, true).unwrap();
        let jase = seeded.into_iter().find(|e| e.handle == "Jase").unwrap();
        let before_skills = jase.skills.len();

        for i in 0..2 {
            let mut t = Task::new(format!("接口开发 {i}"), String::new(), None, false, vec![]);
            t.employee_id = Some(jase.id.clone());
            t.status = "failed".to_string();
            t.retry_count = 1;
            t.review_note = Some("缺少边界单测与空值校验".to_string());
            db::insert_task(&conn, &t).unwrap();
        }

        let scan = run_rule_probes(&conn, root).unwrap();
        assert!(scan.insights_created >= 1);
        let insights = db::list_insights(&conn, Some("new"), 20).unwrap();
        let evo = insights
            .iter()
            .find(|i| i.action_type == "evolve_employee")
            .expect("应生成数字员工技能自进化提案");

        let exec = execute_insight_action(&conn, root, &evo.id).unwrap();
        assert!(exec.message.contains("沉淀技能 SOP"));
        let updated = db::get_employee(&conn, &jase.id).unwrap().unwrap();
        assert_eq!(updated.skills.len(), before_skills + 1);
        assert!(updated
            .skills
            .last()
            .unwrap()
            .instructions
            .contains("缺少边界单测"));
    }

    #[test]
    fn probe6_detects_stalled_review_and_clarification_and_respects_dismissed_titles() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = db::init(&root.join("probe6.db")).unwrap();

        let old_4d = (Local::now() - Duration::days(4))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let old_3d = (Local::now() - Duration::days(3))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();

        let mut t_review = Task::new("旧待审任务".into(), String::new(), None, false, vec![]);
        t_review.status = "waiting_review".to_string();
        db::insert_task(&conn, &t_review).unwrap();
        conn.execute(
            "UPDATE tasks SET updated_at = ?1 WHERE id = ?2",
            params![old_4d, t_review.id],
        )
        .unwrap();

        let t_clar = Task::new("旧澄清任务".into(), String::new(), None, false, vec![]);
        db::insert_task(&conn, &t_clar).unwrap();
        db::set_task_clarification_question(&conn, &t_clar.id, "请确认接口超时阈值？").unwrap();
        conn.execute(
            "UPDATE tasks SET updated_at = ?1 WHERE id = ?2",
            params![old_3d, t_clar.id],
        )
        .unwrap();

        let scan1 = run_rule_probes(&conn, root).unwrap();
        assert_eq!(scan1.insights_created, 2);
        let insights = db::list_insights(&conn, Some("new"), 10).unwrap();
        assert!(insights
            .iter()
            .any(|i| i.severity == "high" && i.title.contains("澄清问题")));
        assert!(insights
            .iter()
            .any(|i| i.severity == "warn" && i.title.contains("待审核任务")));

        // 忽略其中一条建议后，再建一条同名待审任务应被负反馈标题过滤掉
        let review_insight = insights
            .iter()
            .find(|i| i.title.contains("待审核任务"))
            .unwrap();
        db::resolve_insight(&conn, &review_insight.id, "dismissed", Some("暂不处理")).unwrap();

        let mut t_review2 = Task::new("旧待审任务".into(), String::new(), None, false, vec![]);
        t_review2.status = "waiting_review".to_string();
        db::insert_task(&conn, &t_review2).unwrap();
        conn.execute(
            "UPDATE tasks SET updated_at = ?1 WHERE id = ?2",
            params![old_4d, t_review2.id],
        )
        .unwrap();

        let scan2 = run_rule_probes(&conn, root).unwrap();
        assert_eq!(scan2.insights_created, 0, "已忽略同类标题建议应被抑制");
    }

    #[test]
    fn auto_cloud_reflect_gate_requires_five_updated_tasks_and_24h_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("reflect_gate.db")).unwrap();

        for i in 0..4 {
            let t = Task::new(format!("任务 {i}"), String::new(), None, false, vec![]);
            db::insert_task(&conn, &t).unwrap();
        }
        assert!(!should_auto_cloud_reflect(&conn, 24, 5));

        let t5 = Task::new("任务 5".into(), String::new(), None, false, vec![]);
        db::insert_task(&conn, &t5).unwrap();
        assert!(should_auto_cloud_reflect(&conn, 24, 5));

        // 记录一次复盘后，24h 冷却期内不再触发
        let now = db::now_string();
        db::record_reflection_run(&conn, "cloud_reflect", &now, 100, 1, 0, "done", "ok").unwrap();
        assert!(!should_auto_cloud_reflect(&conn, 24, 5));
    }

    #[test]
    fn auto_embedding_sync_gate_triggers_on_unindexed_docs_and_respects_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("embed_gate.db")).unwrap();

        // 无文档且无活跃记忆时不触发
        assert!(!should_auto_sync_embeddings(
            &conn,
            "text-embedding-3-small",
            1,
            6
        ));

        // 写入一篇未索引文档后，应触发自动同步
        db::upsert_document(
            &conn,
            "knowledge",
            "knowledge/arch.md",
            "架构设计",
            "",
            "分层架构",
            "系统采用分层架构与向量检索",
            &db::now_string(),
        )
        .unwrap();
        assert!(should_auto_sync_embeddings(
            &conn,
            "text-embedding-3-small",
            1,
            6
        ));

        // 刚刚记录过同步游标后，冷却期内不再触发
        let now = db::now_string();
        db::record_reflection_run(&conn, "embedding_sync", &now, 1, 0, 1, "done", "ok").unwrap();
        assert!(!should_auto_sync_embeddings(
            &conn,
            "text-embedding-3-small",
            1,
            6
        ));
    }
}
