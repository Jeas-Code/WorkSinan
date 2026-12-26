CREATE TABLE goal_objectives(
 id TEXT PRIMARY KEY, goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
 kind TEXT NOT NULL CHECK(kind IN ('delivery','metric','operation')), title TEXT NOT NULL,
 rule TEXT NOT NULL, start_day TEXT NOT NULL, end_day TEXT, created_at TEXT NOT NULL);
CREATE INDEX objective_goal ON goal_objectives(goal_id);
CREATE TABLE goal_evidence(id TEXT PRIMARY KEY, objective_id TEXT NOT NULL REFERENCES goal_objectives(id) ON DELETE CASCADE,
 task_id TEXT NOT NULL, filename TEXT NOT NULL, snapshot_path TEXT NOT NULL, note TEXT NOT NULL,
 created_at TEXT NOT NULL, request_id TEXT NOT NULL, UNIQUE(objective_id, request_id));
CREATE TABLE goal_verdicts(goal_id TEXT NOT NULL,version INTEGER NOT NULL,assessment TEXT NOT NULL,created_at TEXT NOT NULL,PRIMARY KEY(goal_id,version));
CREATE TABLE goal_seals(milestone_id TEXT PRIMARY KEY REFERENCES goal_milestones(id) ON DELETE CASCADE,
 manifest TEXT NOT NULL);
CREATE TRIGGER expire_old_review AFTER UPDATE OF status ON goal_milestones
 WHEN NEW.status IN ('in_progress','pending','blocked') AND OLD.status IN ('completed','verifying')
 BEGIN
 DELETE FROM goal_seals WHERE milestone_id=NEW.id;
 DELETE FROM goal_review_sessions WHERE task_id=OLD.review_task_id;
 END;
