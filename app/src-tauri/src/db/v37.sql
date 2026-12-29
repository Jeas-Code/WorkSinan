CREATE TABLE archive_receipts(
    task_id TEXT NOT NULL, revision INTEGER NOT NULL, rel_path TEXT NOT NULL, phase TEXT NOT NULL,
    PRIMARY KEY(task_id, revision)
);
CREATE TABLE meeting_task_links(
    document_id TEXT NOT NULL, todo_key TEXT NOT NULL,task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    PRIMARY KEY(document_id,todo_key)
);
CREATE INDEX completed_tasks ON tasks(completed_at) WHERE completed_at IS NOT NULL;
