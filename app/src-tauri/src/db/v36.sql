ALTER TABLE tasks ADD COLUMN autonomy_mode TEXT CHECK(autonomy_mode IN ('smart','conservative','autonomous'));
ALTER TABLE tasks ADD COLUMN scheduled_at TEXT;
ALTER TABLE tasks ADD COLUMN weak_depends_on TEXT NOT NULL DEFAULT '[]';
ALTER TABLE tasks ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tasks ADD COLUMN completed_at TEXT;
UPDATE tasks SET completed_at=reviewed_at WHERE status='done';
CREATE TABLE task_events(
    event_id INTEGER PRIMARY KEY, task_id TEXT NOT NULL, action TEXT NOT NULL,
    revision INTEGER NOT NULL, detail TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL
);
CREATE INDEX task_events_by_id ON task_events(task_id,revision);
CREATE TRIGGER task_revision AFTER UPDATE OF status,clarification_question,depends_on,weak_depends_on,project_id,blocked,title,description,review_note,autonomy_mode ON tasks
BEGIN
    UPDATE tasks SET revision=OLD.revision+1,
        completed_at=CASE WHEN NEW.status<>'done' THEN NULL WHEN OLD.status<>'done' THEN NEW.updated_at ELSE OLD.completed_at END
        WHERE id=NEW.id;
    INSERT INTO task_events(task_id,action,revision,created_at)
        SELECT NEW.id,NEW.status,OLD.revision+1,NEW.updated_at WHERE OLD.status<>NEW.status;
END;
CREATE TRIGGER check_task_insert BEFORE INSERT ON tasks
WHEN EXISTS(SELECT 1 FROM projects WHERE id=NEW.project_id AND archived=1)
BEGIN SELECT RAISE(ABORT,'项目已归档'); END;
CREATE TRIGGER check_task_update BEFORE UPDATE ON tasks
WHEN EXISTS(SELECT 1 FROM projects WHERE id IN (NEW.project_id,OLD.project_id) AND archived=1)
BEGIN SELECT RAISE(ABORT,'项目已归档，任务只读'); END;
CREATE TRIGGER check_task_delete BEFORE DELETE ON tasks
WHEN EXISTS(SELECT 1 FROM projects WHERE id=OLD.project_id AND archived=1)
BEGIN SELECT RAISE(ABORT,'项目已归档，任务只读'); END;
CREATE TRIGGER check_task_start BEFORE UPDATE OF status ON tasks
WHEN NEW.status='running' AND (NEW.blocked IS NOT NULL OR NEW.clarification_question IS NOT NULL)
BEGIN SELECT RAISE(ABORT,'任务尚有未解决的阻塞项'); END;
ALTER TABLE task_runs ADD COLUMN employee_snapshot TEXT;
ALTER TABLE task_runs ADD COLUMN project_snapshot TEXT;
CREATE TRIGGER task_run_snapshot AFTER INSERT ON task_runs BEGIN
    UPDATE task_runs SET employee_snapshot=(SELECT employee_id FROM tasks WHERE id=NEW.task_id),
        project_snapshot=(SELECT project_id FROM tasks WHERE id=NEW.task_id) WHERE id=NEW.id;
END;
