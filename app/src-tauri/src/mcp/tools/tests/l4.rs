use super::*;
use crate::goal_engine::{self, evidence, planner, policy};
use crate::scheduler::advance_goal_milestones_for_goal;
use chrono::{Duration, Local};

fn fixture(root: &Path, kind: &str) -> (Arc<McpShared>, db::Goal, String) {
    let state = test_state(root);
    let c = state.db.lock().unwrap();
    db::seed_default_employees(&c, true).unwrap();
    let group = db::seed_default_chat_group(&c).unwrap().unwrap();
    let owner = db::get_employee_by_handle(&c, "Jase").unwrap().unwrap();
    let reviewer = db::get_employee_by_handle(&c, "晓诗").unwrap().unwrap();
    let g = db::insert_goal(
        &c,
        &serde_json::from_value(json!({
            "title":format!("隔离测试 {kind}"),"ownerEmployeeId":owner.id,"groupId":group.id,
            "workDir":root.to_string_lossy(),"planningPhase":"planning","dailyTurnBudget":1
        }))
        .unwrap(),
    )
    .unwrap();
    drop(c);
    let ms=upsert_goal_milestones_impl(&state,&json!({"goal_id":g.id,"planning_phase":"awaiting_approval","milestones":[{
        "title":"开发与交付","owner_employee_id":owner.id,"reviewer_employee_id":reviewer.id,"status":"in_progress","require_review":true,"acceptance_criteria":"核对原始文件和输出"
    }]})).unwrap();
    let mid = ms["milestones"][0]["id"].as_str().unwrap();
    let c = state.db.lock().unwrap();
    let g = db::get_goal(&c, &g.id).unwrap().unwrap();
    let day = Local::now().date_naive();
    let oid = evidence::configure(
        &c,
        &g.id,
        &evidence::Rule {
            kind: kind.into(),
            title: "核对证据".into(),
            milestone_id: mid.into(),
            filename: if kind == "metric" {
                "metric.json"
            } else {
                "RESULT.md"
            }
            .into(),
            start_day: day - Duration::days(2),
            end_day: Some(day),
            unit: Some("条".into()),
            target: Some(130.0),
        },
    )
    .unwrap();
    assert!(policy::approve(&c, &g).is_ok());
    db::update_goal_planning_phase(&c, &g.id, "executing").unwrap();
    let g = db::get_goal(&c, &g.id).unwrap().unwrap();
    drop(c);
    (state, g, oid)
}
fn save(c: &Connection, root: &Path, t: &db::Task, name: &str, content: &str) {
    let dir = runner::output_dir_for(root, &t.id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), content).unwrap();
    db::set_task_output_dir(c, &t.id, &dir.to_string_lossy()).unwrap();
    db::set_task_status(c, &t.id, "done", Some(100)).unwrap();
}
fn request(t: &db::Task, oid: &str, k: &str) -> Value {
    json!({"objective_id":oid,"task_id":t.id,"goal_id":t.goal_id,"request_id":k,"note":"隔离测试来源"})
}
// Optional retained fixtures. Only a newly created directory under the explicit test root is used.
struct Sandbox {
    dir: Option<tempfile::TempDir>,
    keep: bool,
}
impl Sandbox {
    fn new(case: &str) -> Self {
        let root = std::env::var_os("WORKSINAN_L4_FIXTURES");
        let dir = match &root {
            Some(path) => tempfile::Builder::new()
                .prefix(case)
                .tempdir_in(path)
                .unwrap(),
            None => tempfile::tempdir().unwrap(),
        };
        Self {
            dir: Some(dir),
            keep: root.is_some(),
        }
    }
    fn path(&self) -> &Path {
        self.dir.as_ref().unwrap().path()
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        if self.keep {
            let path = self.dir.take().unwrap().keep();
            println!("isolated fixture {}", path.display());
        }
    }
}

#[tokio::test]
async fn l4_review_reject_rework_approve_and_stale_evidence() {
    let tmp = Sandbox::new("delivery-");
    let root = tmp.path();
    let (state, g, oid) = fixture(root, "delivery");
    let t = {
        let c = state.db.lock().unwrap();
        assert_eq!(planner::reconcile(&c, &g).unwrap(), 1);
        assert_eq!(planner::reconcile(&c, &g).unwrap(), 0);
        let t = db::all_goal_tasks(&c, &g.id).unwrap().remove(0);
        assert!(policy::admission(&c, &t).is_ok());
        assert!(goal_engine::check_final(&c, &g.id).is_err());
        t
    };
    for op in ["reject", "approve"] {
        {
            let c = state.db.lock().unwrap();
            save(&c, root, &t, "RESULT.md", op);
            let arg = request(&t, &oid, op);
            let result = evidence::submit(&c, root, &arg, false).unwrap();
            assert_eq!(result, evidence::submit(&c, root, &arg, false).unwrap());
        }
        assert_eq!(
            advance_goal_milestones_for_goal(&state.db, &state.cfg, &g).await,
            1
        );
        let (review, args) = {
            let c = state.db.lock().unwrap();
            let m = db::list_goal_milestones(&c, &g.id).unwrap().remove(0);
            let review = db::get_task(&c, m.review_task_id.as_deref().unwrap())
                .unwrap()
                .unwrap();
            assert!(policy::admission(&c, &review).is_ok());
            let (dir, _) = runner::prepare_context(root, &c, &review, "AGENTS.md").unwrap();
            db::set_task_dispatch(&c, &review.id, "claude_cli", &dir.to_string_lossy()).unwrap();
            let ticket: String = c
                .query_row(
                    "SELECT ticket FROM goal_review_sessions WHERE task_id=?1",
                    [&review.id],
                    |r| r.get(0),
                )
                .unwrap();
            let args = json!({"milestone_id":m.id,"review_task_id":review.id,"review_ticket":ticket,"reviewer_employee_id":review.employee_id,"decision":op,"summary":"核对样例"});
            (review, args)
        };
        let mut fake = args.clone();
        fake["review_ticket"] = json!("wrong");
        assert!(resolve_milestone_review_impl(&state, root, &fake).is_err());
        let res = resolve_milestone_review_impl(&state, root, &args).unwrap();
        assert_eq!(res["decision"], op);
        assert!(resolve_milestone_review_impl(&state, root, &args).is_err());
        let c = state.db.lock().unwrap();
        db::set_task_status(&c, &review.id, "done", Some(100)).unwrap();
        if op == "reject" {
            assert_eq!(db::get_task(&c, &t.id).unwrap().unwrap().status, "todo")
        }
    }
    let c = state.db.lock().unwrap();
    goal_engine::check_final(&c, &g.id).unwrap();
    save(&c, root, &t, "RESULT.md", "已替换");
    assert!(db::complete_goal_verification_db(&c, &g.id).is_err());
    save(&c, root, &t, "RESULT.md", "approve");
    let result = db::complete_goal_verification_db(&c, &g.id).unwrap();
    assert_eq!(result.status, "completed");
    assert!(db::complete_goal_verification_db(&c, &g.id).is_err());
}

#[test]
fn l4_metric_corrections_and_zero_denominator() {
    let tmp = Sandbox::new("metric-");
    let root = tmp.path();
    let (state, g, oid) = fixture(root, "metric");
    let c = state.db.lock().unwrap();
    planner::reconcile(&c, &g).unwrap();
    let t = db::all_goal_tasks(&c, &g.id).unwrap().remove(0);
    let day = Local::now().date_naive();
    for (n, d, want) in [(100, 0, "missing"), (115, 1, "missed"), (130, 1, "met")] {
        let raw = json!({"day":day,"complete":true,"unit":"条","numerator":n,"denominator":d,"source":"隔离测试"});
        save(&c, root, &t, "metric.json", &raw.to_string());
        let result = evidence::submit(&c, root, &request(&t, &oid, want), true);
        assert_eq!(result.is_err(), d == 0);
        assert_eq!(
            evidence::assessments(&c, &g.id, day).unwrap()[0]["status"],
            want
        );
    }
    assert_eq!(
        evidence::assessments(&c, &g.id, day - Duration::days(1)).unwrap()[0]["status"],
        "observing"
    );
}

#[test]
fn l4_disabled_stall_alerts_keep_daily_work_and_respect_reapproval() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, g, _) = fixture(tmp.path(), "operation");
    let c = state.db.lock().unwrap();
    c.execute(
        "UPDATE goals SET stall_timeout_minutes=0 WHERE id=?1",
        [&g.id],
    )
    .unwrap();
    let listed = db::list_active_executing_goals(&c).unwrap();
    assert_eq!(listed.len(), 1);
    let day = Local::now().date_naive();
    assert_eq!(
        evidence::due(&c, &listed[0], day - Duration::days(1)).unwrap(),
        2
    );
    let later = chrono::Utc::now() + Duration::hours(2);
    assert!(crate::scheduler::detect_stalled_executing_goals(&c, &later).is_empty());
    db::update_goal_planning_phase(&c, &g.id, "awaiting_approval").unwrap();
    assert_eq!(evidence::due(&c, &listed[0], day).unwrap(), 0);
    assert_eq!(db::all_goal_tasks(&c, &g.id).unwrap().len(), 2);
}

#[test]
fn l4_daily_backfill_and_duplicate_callbacks() {
    let tmp = Sandbox::new("operation-");
    let root = tmp.path();
    let (state, g, oid) = fixture(root, "operation");
    let c = state.db.lock().unwrap();
    let day = Local::now().date_naive();
    assert_eq!(evidence::due(&c, &g, day).unwrap(), 3);
    assert_eq!(evidence::due(&c, &g, day).unwrap(), 0);
    assert_eq!(planner::reconcile(&c, &g).unwrap(), 0);
    assert_eq!(
        evidence::assessments(&c, &g.id, day).unwrap()[0]["status"],
        "missing"
    );
    for t in db::all_goal_tasks(&c, &g.id).unwrap() {
        save(&c, root, &t, "RESULT.md", "检查记录");
        evidence::submit(&c, root, &request(&t, &oid, &t.id), false).unwrap();
    }
    let a = evidence::assessments(&c, &g.id, day).unwrap().remove(0);
    assert_eq!(a["verified"], 3);
    assert_eq!(a["late"], 2);
    assert_eq!(a["status"], "met");
}

#[test]
fn l4_pause_ownership_decisions_and_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, g, _) = fixture(tmp.path(), "delivery");
    let c = state.db.lock().unwrap();
    planner::reconcile(&c, &g).unwrap();
    let mut task = db::all_goal_tasks(&c, &g.id).unwrap().remove(0);
    task.goal_id = None;
    task.milestone_id = None;
    task.title = "更名".into();
    db::update_task(&c, &task).unwrap();
    let task = db::get_task(&c, &task.id).unwrap().unwrap();
    assert_eq!(task.goal_id.as_ref(), Some(&g.id));
    assert!(task.milestone_id.is_some());
    let d = policy::decision(&c, &g.id, "审批").unwrap();
    assert_eq!(d, policy::decision(&c, &g.id, "审批").unwrap());
    assert!(goal_engine::answer(&c, "wrong", &d, "错目标").is_err());
    goal_engine::answer(&c, &g.id, &d, "确认").unwrap();
    assert!(goal_engine::answer(&c, &g.id, &d, "重复").is_err());
    assert!(db::consume_goal_turn_budget(&c, &g.id, "2026-10-01").unwrap());
    assert!(!db::consume_goal_turn_budget(&c, &g.id, "2026-10-01").unwrap());
    assert!(db::consume_goal_turn_budget(&c, &g.id, "2026-10-02").unwrap());
    c.execute("UPDATE goals SET status='paused' WHERE id=?1", [&g.id])
        .unwrap();
    assert!(policy::admission(&c, &task).is_err());
    assert!(db::claim_task_for_mcp(&c, &task.id, "ignored").is_err());
    db::delete_goal(&c, &g.id).unwrap();
    assert!(!db::get_task(&c, &task.id).unwrap().unwrap().auto_run);
}

#[test]
fn l4_handoff_fences_old_node_and_replays_receipts() {
    use goal_engine::handoff::*;
    let dir = tempfile::tempdir().unwrap();
    let (state, g, _) = fixture(dir.path(), "delivery");
    let c = state.db.lock().unwrap();
    assert!(freeze(&c, &g.id, "other").is_err());
    let file = dir.path().join("isolated-peer.db");
    c.backup(rusqlite::DatabaseName::Main, &file, None).unwrap();
    let peer = db::init(&file).unwrap();
    peer.execute("UPDATE goals SET status='paused' WHERE id=?1", [&g.id])
        .unwrap();
    for (db, id) in [(&*c, "other"), (&peer, "first")] {
        db.execute("INSERT INTO execution_nodes VALUES(?1,1,1)", [id])
            .unwrap();
    }
    let request = freeze(&c, &g.id, "other").unwrap();
    receive(&peer, &request, "first").unwrap();
    assert!(!local(&c, &g.id).unwrap() && !local(&peer, &g.id).unwrap());
    assert!(confirm(&c, &request, "other", "released").is_err());
    for _ in 0..2 {
        confirm(&c, &request, "other", "ready").unwrap();
    }
    for _ in 0..2 {
        confirm(&peer, &request, "first", "released").unwrap();
    }
    assert!(policy::active(&c, &g.id).is_err());
    assert!(policy::active(&peer, &g.id).is_ok());
    assert!(db::list_active_executing_goals(&c).unwrap().is_empty());
    assert_eq!(db::list_active_executing_goals(&peer).unwrap().len(), 1);
    assert!(receive(&peer, &request, "first").is_err());
}

#[test]
fn l4_transaction_rolls_back_status_if_event_cannot_persist() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, g, _) = fixture(tmp.path(), "delivery");
    let c = state.db.lock().unwrap();
    planner::reconcile(&c, &g).unwrap();
    let task = db::all_goal_tasks(&c, &g.id).unwrap().remove(0);
    c.execute_batch("CREATE TEMP TRIGGER fail_event BEFORE INSERT ON goal_events BEGIN SELECT RAISE(ABORT,'full'); END;").unwrap();
    assert!(db::set_task_status(&c, &task.id, "done", Some(100)).is_err());
    assert_eq!(db::get_task(&c, &task.id).unwrap().unwrap().status, "todo");
    c.execute_batch("DROP TRIGGER fail_event").unwrap();
    db::set_task_status(&c, &task.id, "done", Some(100)).unwrap();
    db::set_task_status(&c, &task.id, "done", Some(100)).unwrap();
    let count = || {
        db::list_unhandled_goal_events(&c, Some(&g.id), 10)
            .unwrap()
            .len()
    };
    assert_eq!(count(), 1);
    c.execute(
        "UPDATE goal_events SET lease_until='2099-01-01' WHERE goal_id=?1",
        [&g.id],
    )
    .unwrap();
    assert_eq!(count(), 0);
    c.execute(
        "UPDATE goal_events SET lease_until='2000-01-01' WHERE goal_id=?1",
        [&g.id],
    )
    .unwrap();
    assert_eq!(count(), 1);
}

#[test]
fn l4_draft_version_and_scoped_facts() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, g, _) = fixture(tmp.path(), "delivery");
    let c = state.db.lock().unwrap();
    let stamp = policy::draft_version(&c, &g).unwrap();
    c.execute(
        "UPDATE goal_milestones SET acceptance_criteria='新增依据' WHERE goal_id=?1",
        [&g.id],
    )
    .unwrap();
    assert_ne!(stamp, policy::draft_version(&c, &g).unwrap());
    for (scope, n) in [("a", "100"), ("b", "130")] {
        let path = format!("knowledge/{scope}.md");
        let quote = format!("同名业务指标为 {n}");
        db::upsert_document(
            &c,
            "knowledge",
            &path,
            scope,
            "",
            "",
            &quote,
            &db::now_string(),
        )
        .unwrap();
        let doc = db::get_document_by_rel(&c, &path).unwrap().unwrap();
        let version = crate::knowledge::current(&c, &doc.id).unwrap();
        c.execute("INSERT INTO kb_reviews(version,line,decision,note,expires,actor,created) VALUES(?,1,'confirmed','核对原件','','桌面用户',?)",rusqlite::params![version,db::now_string()]).unwrap();
        db::submit_fact_candidate_for_goal(
            &c,
            "同名业务指标",
            "值",
            n,
            Some(&doc.id),
            &path,
            &quote,
            true,
            1.0,
            "测试",
            None,
            Some(scope),
            "info",
            true,
        )
        .unwrap();
        let visible =
            db::list_canonical_facts_for_goal(&c, Some(scope), None, None, None, 50).unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].fact_value, n);
    }
}

#[test]
fn l4_large_goal_last_missing_item_prevents_final() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, g, _) = fixture(tmp.path(), "delivery");
    let c = state.db.lock().unwrap();
    let stage = db::list_goal_milestones(&c, &g.id).unwrap().remove(0);
    let tx = c.unchecked_transaction().unwrap();
    for n in 0..201 {
        let mut t = db::Task::new(format!("工作单 {n}"), String::new(), None, false, vec![]);
        t.goal_id = Some(g.id.clone());
        t.milestone_id = Some(stage.id.clone());
        if n < 200 {
            t.status = "done".into();
        }
        db::insert_task(&c, &t).unwrap();
    }
    tx.commit().unwrap();
    assert_eq!(db::all_goal_tasks(&c, &g.id).unwrap().len(), 201);
    let report =
        crate::commands::goals::compile_goal_final_report_inner(&c, tmp.path(), &g.id).unwrap();
    assert_eq!(report.task_count, 201);
    assert_eq!(report.done_tasks, 200);
    assert!(db::complete_goal_verification_db(&c, &g.id).is_err());
}

#[test]
fn l4_create_once_and_reject_changed_request() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, g, _) = fixture(tmp.path(), "delivery");
    let mut args = json!({"title":"阶段工作","request_id":"one","goal_id":g.id,"auto_run":true});
    let original = create_subtask_impl(&state, &args).unwrap();
    let duplicate = create_subtask_impl(&state, &args).unwrap();
    assert_eq!(original["taskId"], duplicate["taskId"]);
    args["source_message_id"] = json!("different");
    assert!(create_subtask_impl(&state, &args).is_err());
    args["source_message_id"] = Value::Null;
    args["title"] = json!("另一项");
    assert!(create_subtask_impl(&state, &args).is_err());
    assert_eq!(
        db::all_goal_tasks(&state.db.lock().unwrap(), &g.id)
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn l4_review_without_verdict_blocks_and_forbids_generic_claim() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (state, g, oid) = fixture(root, "delivery");
    {
        let c = state.db.lock().unwrap();
        planner::reconcile(&c, &g).unwrap();
        let t = db::all_goal_tasks(&c, &g.id).unwrap().remove(0);
        save(&c, root, &t, "RESULT.md", "待复核");
        evidence::submit(&c, root, &request(&t, &oid, "submitted"), false).unwrap();
    }
    assert_eq!(
        advance_goal_milestones_for_goal(&state.db, &state.cfg, &g).await,
        1
    );
    let m = db::list_goal_milestones(&state.db.lock().unwrap(), &g.id)
        .unwrap()
        .remove(0);
    let rid = m.review_task_id.unwrap();
    assert!(claim_task_impl(&state, root, &rid).is_err());
    state
        .db
        .lock()
        .unwrap()
        .execute("UPDATE tasks SET tags='[]' WHERE id=?1", [&rid])
        .unwrap();
    assert!(claim_task_impl(&state, root, &rid).is_err());
    let c = state.db.lock().unwrap();
    db::set_task_status(&c, &rid, "done", Some(100)).unwrap();
    assert_eq!(
        db::get_goal_milestone(&c, &m.id).unwrap().unwrap().status,
        "blocked"
    );
    assert!(goal_engine::check_final(&c, &g.id).is_err());
}

#[test]
fn l4_offline_owner_reassignment_keeps_independent_reviewer() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, g, _) = fixture(tmp.path(), "delivery");
    let c = state.db.lock().unwrap();
    planner::reconcile(&c, &g).unwrap();
    c.execute(
        "UPDATE digital_employees SET enabled=0 WHERE id=?1",
        [&g.owner_employee_id],
    )
    .unwrap();
    let m = db::list_goal_milestones(&c, &g.id).unwrap().remove(0);
    let n = planner::reconcile(&c, &g).unwrap();
    let t = db::all_goal_tasks(&c, &g.id).unwrap().remove(0);
    if n == 1 {
        assert_ne!(t.employee_id.as_ref(), Some(&g.owner_employee_id));
        assert_ne!(t.employee_id, m.reviewer_employee_id);
        policy::admission(&c, &t).unwrap();
    } else {
        assert!(!goal_engine::board(&c, &g.id).unwrap()["decisions"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(policy::admission(&c, &t).is_err());
    }
}

#[test]
fn l4_reschedule_only_untouched_steps_and_keep_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, g, _) = fixture(tmp.path(), "delivery");
    let c = state.db.lock().unwrap();
    let input = |seq| {
        serde_json::from_value::<db::GoalMilestoneInput>(json!({"title":format!("后续 {seq}"),"seq":seq,"acceptanceCriteria":"原始标准","ownerEmployeeId":g.owner_employee_id})).unwrap()
    };
    db::upsert_goal_milestones(&c, &g.id, &[input(2), input(3)]).unwrap();
    let ms = db::list_goal_milestones(&c, &g.id).unwrap();
    drop(c);
    let mut args = json!({"goal_id":g.id,"revision_reason":"先验证数据源","milestones":[{"id":ms[1].id,"title":ms[1].title,"seq":3},{"id":ms[2].id,"title":ms[2].title,"seq":2}]});
    let result = upsert_goal_milestones_impl(&state, &args).unwrap();
    assert_eq!(result["goal"]["planningPhase"], "executing");
    assert_eq!(result["milestones"][1]["title"], ms[2].title);
    args["milestones"][1]["acceptance_criteria"] = json!("降低标准");
    assert!(upsert_goal_milestones_impl(&state, &args).is_err());
    let c = state.db.lock().unwrap();
    assert_eq!(
        db::list_goal_milestones(&c, &g.id).unwrap()[1].acceptance_criteria,
        "原始标准"
    );
}

#[test]
fn l4_objective_update_and_delete_guards() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, g, oid) = fixture(tmp.path(), "delivery");
    let c = state.db.lock().unwrap();
    let (_, orig) = evidence::rules(&c, &g.id).unwrap().pop().unwrap();

    // Executing goal rejects both update and delete.
    assert!(evidence::update(&c, &g.id, &oid, &orig).is_err());
    assert!(evidence::remove(&c, &g.id, &oid).is_err());

    // Return to awaiting_approval: update & delete work when no evidence exists, and shift draft_version.
    db::update_goal_planning_phase(&c, &g.id, "awaiting_approval").unwrap();
    let fresh_goal = db::get_goal(&c, &g.id).unwrap().unwrap();
    let v1 = policy::draft_version(&c, &fresh_goal).unwrap();
    let mut edited = orig.clone();
    edited.title = "更新后的交付口径".into();
    edited.filename = "report_v2.md".into();
    evidence::update(&c, &g.id, &oid, &edited).unwrap();
    let v2 = policy::draft_version(&c, &fresh_goal).unwrap();
    assert_ne!(v1, v2);
    assert_eq!(
        evidence::rules(&c, &g.id).unwrap()[0].1.filename,
        "report_v2.md"
    );

    // Add a second objective and confirm duplicate filename is rejected on update, then delete it cleanly.
    let mut second = edited.clone();
    second.title = "补充交付".into();
    second.filename = "appendix.md".into();
    let oid2 = evidence::configure(&c, &g.id, &second).unwrap();
    second.filename = "report_v2.md".into();
    assert!(evidence::update(&c, &g.id, &oid2, &second).is_err());
    evidence::remove(&c, &g.id, &oid2).unwrap();
    assert_eq!(evidence::rules(&c, &g.id).unwrap().len(), 1);

    // Approve, submit evidence, return to awaiting_approval: delete is blocked and identity fields are locked.
    policy::approve(&c, &fresh_goal).unwrap();
    db::update_goal_planning_phase(&c, &g.id, "executing").unwrap();
    let active_goal = db::get_goal(&c, &g.id).unwrap().unwrap();
    assert_eq!(planner::reconcile(&c, &active_goal).unwrap(), 1);
    let t = db::all_goal_tasks(&c, &g.id).unwrap().pop().unwrap();
    save(&c, tmp.path(), &t, "report_v2.md", "已交付内容");
    evidence::submit(&c, tmp.path(), &request(&t, &oid, "ev-1"), false).unwrap();

    db::update_goal_planning_phase(&c, &g.id, "awaiting_approval").unwrap();
    assert!(evidence::remove(&c, &g.id, &oid).is_err());
    let mut bad_edit = edited.clone();
    bad_edit.filename = "renamed.md".into();
    assert!(evidence::update(&c, &g.id, &oid, &bad_edit).is_err());
    let mut safe_edit = edited.clone();
    safe_edit.title = "补充口径说明".into();
    evidence::update(&c, &g.id, &oid, &safe_edit).unwrap();
    assert_eq!(
        evidence::rules(&c, &g.id).unwrap()[0].1.title,
        "补充口径说明"
    );
}
