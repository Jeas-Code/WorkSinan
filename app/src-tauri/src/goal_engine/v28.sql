ALTER TABLE goal_events ADD COLUMN lease_until TEXT;
ALTER TABLE goal_events ADD COLUMN lease_message TEXT;
CREATE INDEX goal_wakeups ON goal_events(handled,lease_until,goal_id);
CREATE TABLE goal_progress(task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
 changed_at TEXT NOT NULL, state TEXT NOT NULL);
INSERT INTO goal_progress SELECT id,COALESCE(created_at,datetime('now','localtime')),status FROM tasks WHERE goal_id IS NOT NULL;
CREATE TRIGGER goal_progress_init AFTER INSERT ON tasks WHEN NEW.goal_id IS NOT NULL BEGIN
 INSERT INTO goal_progress VALUES(NEW.id,NEW.created_at,NEW.status);
END;
CREATE TRIGGER goal_progress_update AFTER UPDATE OF status ON tasks WHEN NEW.goal_id IS NOT NULL AND NEW.status<>OLD.status BEGIN
 INSERT INTO goal_progress VALUES(NEW.id,NEW.updated_at,NEW.status) ON CONFLICT(task_id) DO UPDATE SET changed_at=excluded.changed_at,state=excluded.state;
 DELETE FROM goal_review_sessions WHERE task_id=NEW.id AND NEW.status!='running';
 INSERT INTO goal_events(id,goal_id,event_type,source_task_id,payload_json,created_at)
 SELECT lower(hex(randomblob(16))),NEW.goal_id,'task_'||NEW.status,NEW.id,json_object('title',NEW.title,'milestoneId',NEW.milestone_id,'detail',COALESCE(NEW.review_note,NEW.status)),NEW.updated_at
 WHERE NEW.status IN ('failed','done','waiting_review') AND NEW.clarification_question IS NULL;
END;
CREATE TRIGGER goal_content_change AFTER UPDATE OF description,attachments,verify_cmd,depends_on,context_doc_ids,work_dir ON tasks
 WHEN NEW.goal_id IS NOT NULL AND (OLD.description IS NOT NEW.description OR OLD.attachments IS NOT NEW.attachments OR OLD.verify_cmd IS NOT NEW.verify_cmd OR OLD.depends_on IS NOT NEW.depends_on OR OLD.context_doc_ids IS NOT NEW.context_doc_ids OR OLD.work_dir IS NOT NEW.work_dir)
 BEGIN
 SELECT RAISE(ABORT,'已结束目标不能直接修改交付内容') WHERE EXISTS(SELECT 1 FROM goals WHERE id=NEW.goal_id AND status IN ('completed','archived'));
 UPDATE tasks SET status='todo',progress=0,auto_run=0 WHERE id=NEW.id;
 UPDATE tasks SET auto_run=0 WHERE id IN(SELECT review_task_id FROM goal_milestones WHERE id=NEW.milestone_id);
 UPDATE goal_milestones SET status='in_progress',completed_at=NULL,review_task_id=NULL,baseline_artifacts='[]' WHERE id=NEW.milestone_id;
 UPDATE goals SET planning_phase='awaiting_approval' WHERE id=NEW.goal_id;
 END;
