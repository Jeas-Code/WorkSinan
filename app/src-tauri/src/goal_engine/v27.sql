CREATE TABLE goal_policies(goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
 version INTEGER NOT NULL, snapshot TEXT NOT NULL, approved_at TEXT NOT NULL, PRIMARY KEY(goal_id,version));
CREATE TABLE goal_decisions(id TEXT PRIMARY KEY,goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
 version INTEGER NOT NULL, reason TEXT NOT NULL, created_at TEXT NOT NULL, answer TEXT, answered_at TEXT);
CREATE UNIQUE INDEX goal_decision_once ON goal_decisions(goal_id,version,reason) WHERE answer IS NULL;
CREATE TABLE goal_review_sessions(task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE, ticket TEXT NOT NULL);
CREATE TABLE goal_budget_entries(id INTEGER PRIMARY KEY,goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
 business_day TEXT NOT NULL, kind TEXT NOT NULL, units INTEGER NOT NULL, created_at TEXT NOT NULL);
CREATE TRIGGER budget_log AFTER UPDATE OF turns_used_today,tokens_used_today ON goals BEGIN
 INSERT INTO goal_budget_entries(goal_id,business_day,kind,units,created_at)
 SELECT NEW.id,NEW.turns_date,'turn',NEW.turns_used_today-IIF(NEW.turns_date=OLD.turns_date,OLD.turns_used_today,0),NEW.updated_at
 WHERE NEW.turns_used_today>IIF(NEW.turns_date=OLD.turns_date,OLD.turns_used_today,0);
 INSERT INTO goal_budget_entries(goal_id,business_day,kind,units,created_at)
 SELECT NEW.id,NEW.turns_date,'token',NEW.tokens_used_today-IIF(NEW.turns_date=OLD.turns_date,OLD.tokens_used_today,0),NEW.updated_at
 WHERE NEW.tokens_used_today>IIF(NEW.turns_date=OLD.turns_date,OLD.tokens_used_today,0);
END;
CREATE TRIGGER goal_task_admission BEFORE UPDATE OF status ON tasks
WHEN NEW.goal_id IS NOT NULL AND NEW.status='running' AND OLD.status!='running'
BEGIN
 SELECT RAISE(ABORT,'目标已暂停、已结束或未批准执行') WHERE NOT EXISTS
 (SELECT 1 FROM goals WHERE id=NEW.goal_id AND status='active' AND planning_phase='executing');
 SELECT RAISE(ABORT,'阶段不可执行') WHERE NEW.milestone_id IS NOT NULL AND NOT EXISTS
 (SELECT 1 FROM goal_milestones WHERE id=NEW.milestone_id AND goal_id=NEW.goal_id AND
 ((status='in_progress' AND review_task_id IS NOT NEW.id) OR (status='verifying' AND review_task_id=NEW.id)));
END;
CREATE TRIGGER goal_task_owner BEFORE INSERT ON tasks WHEN NEW.milestone_id IS NOT NULL AND NOT EXISTS
 (SELECT 1 FROM goal_milestones WHERE id=NEW.milestone_id AND goal_id=NEW.goal_id)
BEGIN SELECT RAISE(ABORT,'任务的里程碑和目标不匹配'); END;
