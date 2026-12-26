CREATE TABLE goal_plans(goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,version INTEGER NOT NULL,
 rationale TEXT NOT NULL, milestones TEXT NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY(goal_id,version));
CREATE TABLE goal_assignments(id INTEGER PRIMARY KEY,goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
 milestone_id TEXT, task_id TEXT, employee_id TEXT NOT NULL, reason TEXT NOT NULL, assigned_at TEXT NOT NULL);
CREATE TABLE goal_handoffs(task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,inputs TEXT NOT NULL,
 assigned_at TEXT NOT NULL, accepted_at TEXT);
CREATE TRIGGER accept_handoff AFTER UPDATE OF status ON tasks WHEN NEW.status='running' BEGIN
 UPDATE goal_handoffs SET accepted_at=NEW.updated_at WHERE task_id=NEW.id AND accepted_at IS NULL;
END;
CREATE TABLE goal_actions(goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,request_id TEXT NOT NULL,
 payload TEXT NOT NULL,task_id TEXT NOT NULL,PRIMARY KEY(goal_id,request_id));
CREATE TRIGGER missing_review_result AFTER UPDATE OF status ON tasks
 WHEN NEW.status IN ('done','failed','waiting_review') AND NEW.clarification_question IS NULL
 AND EXISTS(SELECT 1 FROM goal_milestones WHERE review_task_id=NEW.id AND status='verifying')
 BEGIN
 UPDATE goal_milestones SET status='blocked',blocked_reason='审核任务结束但没有有效裁决，请重试复核',updated_at=NEW.updated_at
 WHERE review_task_id=NEW.id AND status='verifying';
 INSERT INTO goal_events(id,goal_id,event_type,source_task_id,payload_json,created_at)
 VALUES(lower(hex(randomblob(16))),NEW.goal_id,'milestone_verify_failed',NEW.id,json_object('title',NEW.title,'detail','缺少有效复核裁决'),NEW.updated_at);
 END;
