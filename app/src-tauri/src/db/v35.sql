CREATE TABLE IF NOT EXISTS chat_topics (
    id TEXT PRIMARY KEY,
    group_id TEXT NOT NULL REFERENCES chat_groups(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id),
    name TEXT NOT NULL,
    goal_id TEXT UNIQUE,
    archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
    created_at TEXT NOT NULL,
    UNIQUE(group_id, project_id, name)
);
ALTER TABLE chat_messages ADD COLUMN topic_id TEXT REFERENCES chat_topics(id) ON DELETE CASCADE;
CREATE INDEX IF NOT EXISTS idx_chat_messages_topic ON chat_messages(group_id, topic_id, created_at);
CREATE INDEX IF NOT EXISTS idx_chat_topics_project ON chat_topics(project_id, archived);
CREATE TRIGGER task_topic_owner_insert BEFORE INSERT ON tasks
WHEN NEW.topic_id IS NOT NULL AND NOT EXISTS (
  SELECT 1 FROM chat_topics t WHERE t.id=NEW.topic_id AND t.group_id=NEW.source_group_id
      AND t.project_id=NEW.project_id AND t.archived=0
)
BEGIN SELECT RAISE(ABORT, '任务与话题归属不一致或话题已归档'); END;
CREATE TRIGGER task_topic_owner_update BEFORE UPDATE OF topic_id,project_id,source_group_id ON tasks
WHEN (OLD.topic_id IS NOT NULL AND OLD.topic_id IS NOT NEW.topic_id)
  OR (NEW.topic_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM chat_topics t WHERE t.id=NEW.topic_id AND t.group_id=NEW.source_group_id
      AND t.project_id=NEW.project_id
  ))
BEGIN SELECT RAISE(ABORT, '不得修改任务的来源话题归属'); END;
CREATE TRIGGER task_topic_readonly BEFORE UPDATE OF status ON tasks
WHEN NEW.topic_id IS NOT NULL AND NEW.status='running'
  AND EXISTS (SELECT 1 FROM chat_topics t WHERE t.id=NEW.topic_id AND t.archived=1)
BEGIN SELECT RAISE(ABORT, '话题已归档，无法派发任务'); END;
