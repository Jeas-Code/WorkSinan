-- 新轮次冻结执行时的名称和角色。旧记录缺失时保留 NULL，不用当前岗位推断历史。
ALTER TABLE task_runs ADD COLUMN employee_name_snapshot TEXT;
ALTER TABLE task_runs ADD COLUMN role_snapshot TEXT;
ALTER TABLE task_runs ADD COLUMN project_name_snapshot TEXT;
ALTER TABLE task_runs ADD COLUMN task_title_snapshot TEXT;
ALTER TABLE task_runs ADD COLUMN recovery_phase TEXT;
ALTER TABLE task_runs ADD COLUMN recovery_spec TEXT;
ALTER TABLE quota_logs ADD COLUMN run_id INTEGER;
CREATE INDEX idx_quota_run ON quota_logs(run_id);
CREATE INDEX runs_latest_for_recovery ON task_runs(task_id,id DESC);

CREATE TRIGGER task_run_label_snapshot AFTER INSERT ON task_runs
BEGIN
    UPDATE task_runs
       SET (employee_name_snapshot,role_snapshot,project_name_snapshot,task_title_snapshot) = (
            SELECT e.name,e.role,p.name,t.title
              FROM tasks t
              LEFT JOIN digital_employees e ON e.id=t.employee_id
              LEFT JOIN projects p ON p.id=t.project_id
             WHERE t.id=NEW.task_id
       )
     WHERE id=NEW.id;
END;
