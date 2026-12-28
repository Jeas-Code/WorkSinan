//! Local estimates use metered calls (including cached input), never customer documents.
use super::*;
use db::{DigitalEmployee, GoalInput, GoalMilestoneInput};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    group_id: String,
    owner_employee_id: String,
    eligible: Vec<String>,
    reviewers: Vec<String>,
    stages: Vec<GoalMilestoneInput>,
    signals: Vec<String>,
    samples: usize,
    tokens_per_call: i64,
    calls: i64,
    total_token_budget: i64,
}

pub fn eligible(e: &DigitalEmployee) -> bool {
    e.enabled
        && e.permission_level != "readonly"
        && e.profile.pending != Some(true)
        && (e.runtime_mode == "cloud_llm"
            || e.tool_key.as_deref().is_some_and(|s| !s.trim().is_empty()))
}
pub fn reviewer(e: &DigitalEmployee) -> bool {
    eligible(e)
        && crate::mcp::tools::is_reviewer_employee(e)
        && crate::mcp::client::matches_tool_whitelist(
            "resolve_milestone_review",
            &e.allowed_mcp_tools,
        )
}

fn terms(s: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    for word in s.to_lowercase().split(|ch: char| !ch.is_alphanumeric()) {
        if word.len() < 2 {
            continue;
        }
        if word.is_ascii() {
            out.insert(word.to_string());
        } else {
            let chars: Vec<_> = word.chars().collect();
            out.extend(chars.windows(2).map(|w| w.iter().collect::<String>()));
        }
    }
    out
}
fn matches(query: &HashSet<String>, s: &str) -> usize {
    let lower = s.to_lowercase();
    query.iter().filter(|k| lower.contains(k.as_str())).count()
}

struct Candidate {
    id: String,
    role: String,
    skills: String,
    busy: i64,
    done: i64,
    review: bool,
}
impl Candidate {
    fn fit(&self, q: &HashSet<String>) -> usize {
        3 * matches(q, &self.role) + matches(q, &self.skills)
    }
    fn rank(&self, q: &HashSet<String>) -> (usize, i64, i64, &str) {
        (self.fit(q), -self.busy, self.done.min(10), &self.id)
    }
}

fn estimate(c: &Connection, input: &GoalInput) -> Result<(Vec<String>, i64, usize, i64), String> {
    let text = format!(
        "{} {} {}",
        input.title, input.description, input.success_criteria
    )
    .to_lowercase();
    let mut signals = Vec::new();
    for (label, keys) in [
        (
            "资料检索与核对",
            &[
                "资料", "调研", "引用", "来源", "法规", "政策", "检索", "文献",
            ][..],
        ),
        (
            "多部分交付",
            &[
                "指南", "手册", "报告", "模板", "系统", "完整", "视频", "方案", "平台",
            ],
        ),
        (
            "专业判断",
            &[
                "财税", "税务", "审计", "核算", "合规", "跨境", "风险", "架构", "迁移", "软件",
                "接口", "开发", "重构",
            ],
        ),
        (
            "验证与复核",
            &[
                "验收", "案例", "走查", "测试", "核对", "复核", "回归", "审查",
            ],
        ),
        (
            "跨团队或多轮协作",
            &[
                "协作",
                "跨部门",
                "多轮",
                "多阶段",
                "多平台",
                "持续",
                "运营",
                "每日",
                "每周",
            ],
        ),
    ] {
        if keys.iter().any(|k| text.contains(k)) {
            signals.push(label.to_string());
        }
    }
    let mut scale = 0;
    for (i, ch) in text.char_indices() {
        if !ch.is_ascii_digit() || (i > 0 && text.as_bytes()[i - 1].is_ascii_digit()) {
            continue;
        }
        let n = text[i..].bytes().take_while(u8::is_ascii_digit).count();
        let unit = text[i + n..].trim_start();
        if [
            "份", "项", "个", "篇", "章", "页", "套", "轮", "国", "家", "条", "阶段", "万字", "天",
            "周", "字",
        ]
        .iter()
        .any(|u| unit.starts_with(u))
        {
            let mut amount = text[i..i + n].parse::<i64>().unwrap_or(10000);
            if unit.starts_with('字') {
                amount = (amount / 1000).max(1);
            }
            if unit.starts_with("万字") {
                amount = amount.saturating_mul(10);
            }
            scale = scale.max(amount.saturating_sub(1).min(20));
        }
    }
    let detail = (text.chars().count() / 250).min(4) as i64;
    let weight = signals.len() as i64 + detail + scale;
    if scale > 0 {
        signals.push(format!("批量工作量 +{scale}"));
    }
    if detail > 0 {
        signals.push(format!("详细约束 +{detail}"));
    }
    if signals.is_empty() {
        signals.push("单项交付".to_string());
    }
    let mut stmt = c.prepare(
        "SELECT units FROM goal_budget_entries WHERE kind='token' AND units>0 ORDER BY id DESC LIMIT 60",
    ).map_err(sql)?;
    let mut samples = stmt
        .query_map([], |r| r.get::<_, i64>(0))
        .map_err(sql)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql)?;
    samples.sort_unstable();
    let per_call = if samples.len() < 3 {
        180_000
    } else {
        let lo = samples[(samples.len() - 1) / 2];
        let hi = samples[samples.len() / 2];
        (lo + (hi - lo) / 2).clamp(20_000, 2_000_000)
    };
    Ok((signals, weight, samples.len(), per_call))
}

pub fn suggest(c: &Connection, input: &GoalInput) -> Result<Suggestion, String> {
    if input.title.trim().is_empty() {
        return Err("请先填写目标标题".into());
    }
    let mut topic = terms(&input.title);
    // A generic verb like 整理 should not route correspondence to an engineer.
    if ["邮件", "纪要", "文档归档", "会议记录"]
        .iter()
        .any(|k| input.title.contains(k))
    {
        topic.extend(terms("会议 纪要 文档 归档"));
    }
    let detail = terms(&format!("{} {}", input.description, input.success_criteria));
    let mut stmt = c.prepare(
        "SELECT employee_id, COUNT(*) FILTER(WHERE status IN ('todo','running','waiting_review')),
            COUNT(*) FILTER(WHERE status='done') FROM tasks WHERE employee_id IS NOT NULL GROUP BY employee_id",
    ).map_err(sql)?;
    let load = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?),
            ))
        })
        .map_err(sql)?
        .collect::<Result<HashMap<_, _>, _>>()
        .map_err(sql)?;
    let people: Vec<_> = db::list_employees(c, true)?
        .into_iter()
        .filter(eligible)
        .map(|e| {
            let (busy, done) = load.get(&e.id).copied().unwrap_or_default();
            let skills = e
                .skills
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            Candidate {
                review: reviewer(&e),
                id: e.id,
                role: format!("{} {} {}", e.role, e.profile.department, e.profile.tags),
                skills: format!("{} {} {}", skills, e.profile.deliverables, e.bio),
                busy,
                done,
            }
        })
        .collect();
    let fit = |e: &Candidate| 3 * e.fit(&topic) + e.fit(&detail);
    let groups = db::list_chat_groups(c)?;
    let (group, team) = groups
        .iter()
        .filter(|g| input.group_id.is_empty() || g.id == input.group_id)
        .map(|g| {
            (
                g,
                people
                    .iter()
                    .filter(|p| g.member_ids.is_empty() || g.member_ids.contains(&p.id))
                    .collect::<Vec<_>>(),
            )
        })
        .filter(|(_, t)| !t.is_empty())
        .max_by_key(|(g, t)| {
            let best = t.iter().map(|e| fit(e)).max().unwrap_or(0);
            (
                best > 0,
                best + matches(&topic, &g.name)
                    + usize::from(t.len() > 1 && t.iter().any(|e| e.review)) * 4,
                g.default_work_dir.is_none(),
                std::cmp::Reverse(t.len()),
            )
        })
        .ok_or("群内没有可执行的员工，请检查分工、工具和权限或切换群组")?;
    let reviewers: Vec<_> = team
        .iter()
        .filter(|e| e.review)
        .map(|e| e.id.clone())
        .collect();
    let available: Vec<_> = team
        .iter()
        .copied()
        .filter(|e| !(e.review && reviewers.len() == 1 && team.len() > 1))
        .collect();
    let lead = available
        .iter()
        .copied()
        .max_by_key(|e| (fit(e), !e.review, -e.busy, e.done.min(10), &e.id))
        .ok_or("没有可用负责人")?;
    let (signals, weight, samples, tokens_per_call) = estimate(c, input)?;
    let technical = ["程序", "软件", "代码", "开发", "接口", "修复", "重构"]
        .iter()
        .any(|k| input.title.contains(k));
    let mut specs = Vec::new();
    if weight > 0 {
        specs.push(if technical {
            (
                "需求分析与复现",
                "研发 工程 分析 测试",
                "列出范围、复现步骤、依赖与可验证的预期结果。",
            )
        } else {
            (
                "范围与资料梳理",
                "资料 知识库 调研 整理 检索",
                "明确范围、资料来源、待确认项和交接清单。",
            )
        });
    }
    specs.push((
        if technical {
            "实现与交付"
        } else {
            "核心成果交付"
        },
        "",
        "逐项对照目标要求交付可用成果，记录依据和未决问题。",
    ));
    if weight >= 2 {
        specs.push(if technical {
            (
                "回归验证与交接",
                "研发 工程 测试 回归",
                "执行关键路径回归，记录结果、遗留问题与交接材料。",
            )
        } else {
            (
                "业务校核与定稿",
                "业务 校核 核算 合规 咨询 编辑 交付",
                "逐项走查成果，修订发现的问题并交付最终版本与检查记录。",
            )
        });
    }
    let mut stages = Vec::new();
    for (i, (title, role, criteria)) in specs.into_iter().enumerate() {
        let q = terms(role);
        let owner = if role.is_empty() {
            lead
        } else {
            available
                .iter()
                .copied()
                .max_by_key(|e| {
                    (
                        // Prefer a second subject specialist for the final pass.
                        i > 0 && e.id != lead.id && e.fit(&topic) > 0 && e.fit(&q) > 0,
                        e.fit(&q) * 4 + if i == 0 { 0 } else { fit(e) },
                        e.id != lead.id,
                        e.rank(&topic),
                    )
                })
                .unwrap_or(lead)
        };
        let review = team
            .iter()
            .filter(|p| p.review && p.id != owner.id)
            .max_by_key(|e| e.rank(&topic));
        stages.push(GoalMilestoneInput {
            id: None,
            seq: Some(i as i64 + 1),
            title: format!("{} · {}", title, input.title.trim()),
            description: format!(
                "围绕「{}」完成{}。{}",
                input.title.trim(),
                title,
                if i > 0 {
                    "接续上一阶段已验收的交付物。"
                } else {
                    ""
                }
            ),
            acceptance_criteria: if role.is_empty() || i == 2 {
                format!("{} {}", criteria, input.success_criteria.trim())
                    .trim()
                    .into()
            } else {
                criteria.into()
            },
            owner_employee_id: Some(owner.id.clone()),
            reviewer_employee_id: review.map(|e| e.id.clone()),
            require_review: Some(true),
            verify_cmd: None,
            status: None,
            blocked_reason: None,
            baseline_artifacts: None,
        });
    }
    // One-off deliveries need only execution and review. Longer projects also
    // include coordination, handovers and complexity-dependent follow-up.
    let calls = if weight == 0 {
        2
    } else {
        2 + stages.len() as i64 * 3 + weight
    };
    let total_token_budget = ((calls * tokens_per_call * 12 + 99_999) / 100_000) * 10_000;
    Ok(Suggestion {
        group_id: group.id.clone(),
        owner_employee_id: lead.id.clone(),
        eligible: team.iter().map(|e| e.id.clone()).collect(),
        reviewers,
        stages,
        signals,
        samples,
        tokens_per_call,
        calls,
        total_token_budget,
    })
}

pub fn validate_team(
    c: &Connection,
    g: &Goal,
    ms: &[GoalMilestone],
    approval: bool,
) -> Result<(), String> {
    let members = policy::members(c, g)?;
    let team: Vec<_> = db::list_employees(c, true)?
        .into_iter()
        .filter(|e| members.contains(&e.id) && eligible(e))
        .collect();
    if !team.iter().any(|e| e.id == g.owner_employee_id) {
        return Err("牵头人已不可用，请重新选人".into());
    }
    for m in ms {
        let owner = m.owner_employee_id.as_ref().ok_or("请指定阶段负责人")?;
        if !team.iter().any(|e| e.id == *owner) {
            return Err(format!("{} 的负责人已不可用", m.title));
        }
        if let Some(r) = &m.reviewer_employee_id {
            if r == owner || !team.iter().any(|e| e.id == *r && reviewer(e)) {
                return Err(format!(
                    "{} 的独立复核人不可用、没有权限或与负责人相同",
                    m.title
                ));
            }
        } else if approval && m.require_review {
            return Err(format!("请为 {} 指定有权限的独立复核人", m.title));
        }
    }
    Ok(())
}

pub fn create(
    c: &Connection,
    mut input: GoalInput,
    mut stages: Vec<GoalMilestoneInput>,
) -> Result<Goal, String> {
    let tx = c.unchecked_transaction().map_err(sql)?;
    if input.total_token_budget.unwrap_or_default() <= 0 {
        return Err("请确认大于零的目标总预算".into());
    }
    if stages.is_empty() {
        return Err("请先生成阶段分工".into());
    }
    input.planning_phase = Some("awaiting_approval".into());
    for (idx, m) in stages.iter_mut().enumerate() {
        if m.acceptance_criteria.trim().is_empty() || m.owner_employee_id.is_none() {
            return Err("请补齐阶段负责人和验收标准".into());
        }
        m.id = None;
        m.seq = Some(idx as i64 + 1);
        m.require_review = Some(true);
        m.status = None;
        m.baseline_artifacts = None;
        m.verify_cmd = None;
        m.blocked_reason = None;
    }
    let goal = db::insert_goal(&tx, &input)?;
    let ms = db::upsert_goal_milestones(&tx, &goal.id, &stages)?;
    validate_team(&tx, &goal, &ms, false)?;
    planner::snapshot(&tx, &goal.id, "新建目标时确认的分工草案")?;
    tx.commit().map_err(sql)?;
    Ok(goal)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (tempfile::TempDir, Connection, GoalInput) {
        let dir = tempfile::tempdir().unwrap();
        let c = db::init(&dir.path().join("test.db")).unwrap();
        db::seed_default_employees(&c, true).unwrap();
        for (name, role) in [
            ("顾问", "公司财税咨询顾问"),
            ("校核", "合规校核与核算交付"),
            ("只读", "财税业务咨询指南专家"),
        ] {
            db::insert_employee(&c,&serde_json::from_value(json!({"name":name,"handle":name,"role":role,"toolKey":"codex_cli","permissionLevel":if name=="只读"{"readonly"}else{"workspace"}})).unwrap()).unwrap();
        }
        db::seed_default_chat_group(&c).unwrap();
        let input = serde_json::from_value(
            json!({"title":"写一份公司财税业务咨询指南","ownerEmployeeId":"","groupId":""}),
        )
        .unwrap();
        (dir, c, input)
    }
    fn apply(input: &mut GoalInput, plan: &Suggestion) {
        input.owner_employee_id = plan.owner_employee_id.clone();
        input.group_id = plan.group_id.clone();
        input.total_token_budget = Some(plan.total_token_budget);
    }
    #[test]
    fn preview_scales_with_scope_and_uses_metered_median() {
        let (_dir, c, mut input) = setup();
        let plan = suggest(&c, &input).unwrap();
        assert_eq!(plan.tokens_per_call, 180_000);
        assert_eq!(plan.stages.len(), 3);
        assert_eq!(plan.calls, 13);
        assert!(db::list_goals(&c, None).unwrap().is_empty());
        let id = |h: &str| db::get_employee_by_handle(&c, h).unwrap().unwrap().id;
        assert_eq!(plan.owner_employee_id, id("顾问"));
        assert!(!plan.eligible.contains(&id("只读")));
        for (m, h) in plan.stages.iter().zip(["资料官", "顾问", "校核"]) {
            assert_eq!(m.owner_employee_id, Some(id(h)));
            assert_eq!(m.reviewer_employee_id, Some(id("晓诗")));
        }
        let mut small = input.clone();
        small.title = "整理一封邮件".into();
        let low = suggest(&c, &small).unwrap();
        assert_eq!(low.stages.len(), 1);
        assert_eq!(low.calls, 2);
        assert!(low.total_token_budget < plan.total_token_budget);
        input.success_criteria = "交付 10 份跨境案例，核对官方来源并复核".into();
        assert!(suggest(&c, &input).unwrap().total_token_budget > plan.total_token_budget);
        apply(&mut input, &plan);
        let g = create(&c, input.clone(), plan.stages).unwrap();
        for n in [244_040, 162_192, 151_790, 885_124] {
            db::consume_goal_token_budget(&c, &g.id, n, "2026-12-28").unwrap();
        }
        assert_eq!(suggest(&c, &input).unwrap().tokens_per_call, 203_116);
    }
    #[test]
    fn cross_day_total_dispatch_and_exhaustion() {
        let (_dir, c, mut input) = setup();
        let plan = suggest(&c, &input).unwrap();
        apply(&mut input, &plan);
        input.total_token_budget = Some(500_000);
        input.daily_token_budget = Some(5);
        input.daily_turn_budget = Some(1);
        let g = create(&c, input.clone(), plan.stages).unwrap();
        assert_eq!(g.planning_phase, "awaiting_approval");
        assert_eq!(planner::reconcile(&c, &g).unwrap(), 0);
        assert_eq!(policy::approve(&c, &g).unwrap(), 1);
        let ms = db::list_goal_milestones(&c, &g.id).unwrap();
        planner::resume_approved(&c, &g.id, &ms).unwrap();
        let m = &ms[0];
        let get = || db::get_goal(&c, &g.id).unwrap().unwrap();
        assert_eq!(planner::reconcile(&c, &get()).unwrap(), 1);
        assert_eq!(planner::reconcile(&c, &get()).unwrap(), 0);
        let t = db::all_goal_tasks(&c, &g.id).unwrap().remove(0);
        assert_eq!(t.employee_id, m.owner_employee_id);
        for _ in 0..55 {
            assert!(db::consume_goal_turn_budget(&c, &g.id, "2026-01-01").unwrap());
        }
        assert_eq!(
            db::consume_goal_token_budget(&c, &g.id, 244040, "2026-01-01").unwrap(),
            (244040, false)
        );
        assert!(db::consume_goal_turn_budget(&c, &g.id, "2026-01-02").unwrap());
        assert_eq!(get().total_turns_used, 56);
        assert_eq!(
            db::consume_goal_token_budget(&c, &g.id, 162192, "2026-01-02").unwrap(),
            (406232, false)
        );
        assert!(policy::admission(&c, &t).is_ok());
        assert_eq!(
            db::consume_goal_token_budget(&c, &g.id, 151790, "2026-01-03").unwrap(),
            (558022, true)
        );
        assert!(policy::admission(&c, &t).unwrap_err().contains("总预算"));
        assert!(!db::consume_goal_turn_budget(&c, &g.id, "2026-01-04").unwrap());
        assert!(db::is_goal_token_budget_exceeded(&get(), "2027-01-01"));
        input.total_token_budget = Some(800000);
        input.planning_phase = Some("awaiting_approval".into());
        let before = policy::draft_version(&c, &get()).unwrap();
        let updated = db::update_goal(&c, &g.id, &input).unwrap();
        assert_eq!(updated.total_tokens_used, 558022);
        assert_ne!(before, policy::draft_version(&c, &updated).unwrap());
        assert!(policy::admission(&c, &t).is_err());
        assert_eq!(policy::approve(&c, &updated).unwrap(), 2);
    }
    #[test]
    fn reapproval_keeps_review_and_blocked_stages_in_place() {
        let (_dir, c, mut input) = setup();
        let plan = suggest(&c, &input).unwrap();
        apply(&mut input, &plan);
        let g = create(&c, input, plan.stages).unwrap();
        let stages = || db::list_goal_milestones(&c, &g.id).unwrap();
        let first = stages()[0].id.clone();
        for status in ["verifying", "blocked", "in_progress"] {
            db::update_goal_milestone_status(&c, &first, status, None).unwrap();
            planner::resume_approved(&c, &g.id, &stages()).unwrap();
            assert_eq!(stages()[0].status, status);
            assert_eq!(stages()[1].status, "pending");
        }
        for m in stages() {
            db::update_goal_milestone_status(&c, &m.id, "completed", None).unwrap();
        }
        planner::resume_approved(&c, &g.id, &stages()).unwrap();
        assert_eq!(
            db::get_goal(&c, &g.id).unwrap().unwrap().planning_phase,
            "verifying"
        );
    }

    #[test]
    fn milestone_edits_distinguish_auto_match_from_omitted_roles() {
        let (_dir, c, mut input) = setup();
        let plan = suggest(&c, &input).unwrap();
        apply(&mut input, &plan);
        let mut edit = plan.stages[0].clone();
        let g = create(&c, input, plan.stages).unwrap();
        let first = db::list_goal_milestones(&c, &g.id).unwrap().remove(0);
        edit.id = Some(first.id);
        edit.owner_employee_id = None;
        edit.reviewer_employee_id = None;
        edit.require_review = None;
        planner::staff(&c, &g, std::slice::from_mut(&mut edit)).unwrap();
        assert_eq!(edit.owner_employee_id, first.owner_employee_id);
        assert_eq!(edit.reviewer_employee_id, first.reviewer_employee_id);
        assert_eq!(edit.require_review, Some(true));
        edit.owner_employee_id = Some(String::new());
        edit.reviewer_employee_id = Some(String::new());
        planner::staff(&c, &g, std::slice::from_mut(&mut edit)).unwrap();
        assert!(edit.owner_employee_id.is_some());
        assert!(edit.reviewer_employee_id.is_some());
        assert_ne!(edit.owner_employee_id, edit.reviewer_employee_id);
        edit.require_review = Some(false);
        edit.reviewer_employee_id = Some(String::new());
        planner::staff(&c, &g, std::slice::from_mut(&mut edit)).unwrap();
        let saved = db::upsert_goal_milestones(&c, &g.id, &[edit]).unwrap();
        assert!(!saved[0].require_review);
        assert_eq!(saved[0].reviewer_employee_id, None);
    }

    #[test]
    fn deferred_handoffs_do_not_hide_new_failures() {
        let (_dir, c, mut input) = setup();
        let plan = suggest(&c, &input).unwrap();
        apply(&mut input, &plan);
        let g = create(&c, input, plan.stages).unwrap();
        for _ in 0..20 {
            db::record_goal_event(&c, &g.id, "task_done", None, "{}").unwrap();
        }
        let failure = db::record_goal_event(&c, &g.id, "task_failed", None, "{}").unwrap();
        let events = db::list_unhandled_goal_events(&c, Some(&g.id), 20).unwrap();
        assert_eq!(events[0].id, failure.id);
        assert_eq!(events.len(), 20);
    }

    #[test]
    fn group_scope_review_and_atomic_create() {
        let (_dir, c, mut input) = setup();
        let id = db::get_employee_by_handle(&c, "顾问").unwrap().unwrap().id;
        let group = db::insert_chat_group(
            &c,
            &serde_json::from_value(json!({"name":"业务组","memberIds":[id]})).unwrap(),
        )
        .unwrap();
        input.group_id = group.id;
        let plan = suggest(&c, &input).unwrap();
        assert_eq!(plan.eligible, vec![id.clone()]);
        assert!(plan.reviewers.is_empty());
        apply(&mut input, &plan);
        let mut bad = plan.stages.clone();
        bad[0].reviewer_employee_id = Some(id);
        assert!(create(&c, input.clone(), bad).is_err());
        assert!(db::list_goals(&c, None).unwrap().is_empty());
        let g = create(&c, input, plan.stages).unwrap();
        assert!(policy::approve(&c, &g).unwrap_err().contains("复核人"));
        assert!(db::all_goal_tasks(&c, &g.id).unwrap().is_empty());
    }
}
