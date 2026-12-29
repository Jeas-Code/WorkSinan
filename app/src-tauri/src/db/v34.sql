CREATE TABLE projects(
    id TEXT PRIMARY KEY, name TEXT NOT NULL COLLATE NOCASE UNIQUE,
    archived INTEGER NOT NULL DEFAULT 0 CHECK(archived IN (0,1)),
    mode TEXT NOT NULL DEFAULT 'smart' CHECK(mode IN ('smart','conservative','autonomous')),
    work_dir TEXT, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, archived_at TEXT
);
ALTER TABLE tasks ADD COLUMN project_id TEXT REFERENCES projects(id);
ALTER TABLE tasks ADD COLUMN topic_id TEXT;
ALTER TABLE tasks ADD COLUMN source_key TEXT;
ALTER TABLE tasks ADD COLUMN blocked TEXT;
ALTER TABLE goals ADD COLUMN project_id TEXT REFERENCES projects(id);
ALTER TABLE documents ADD COLUMN project_id TEXT REFERENCES projects(id);
CREATE INDEX tasks_project_status ON tasks(project_id,status,updated_at);
CREATE INDEX tasks_source_key ON tasks(source_key,blocked);
CREATE INDEX docs_project ON documents(project_id);
CREATE TABLE source_bindings(
    source_key TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id), updated_at TEXT NOT NULL
);
CREATE TABLE source_events(
    source_key TEXT NOT NULL, event_key TEXT NOT NULL, task_id TEXT NOT NULL,
    PRIMARY KEY(source_key,event_key)
);
CREATE TABLE project_assignments(
    id INTEGER PRIMARY KEY, batch TEXT NOT NULL, kind TEXT NOT NULL, object_id TEXT NOT NULL,
    old_project TEXT,new_project TEXT, changed_at TEXT NOT NULL
);
CREATE TABLE share_grants(
    document_id TEXT NOT NULL, project_id TEXT NOT NULL REFERENCES projects(id),
    mode TEXT NOT NULL CHECK(mode IN ('fixed','live')), snapshot TEXT, updated_at TEXT NOT NULL,
    PRIMARY KEY(document_id,project_id), CHECK(mode='live' OR snapshot IS NOT NULL)
);
CREATE TRIGGER drop_document_shares AFTER DELETE ON documents BEGIN
    DELETE FROM share_grants WHERE document_id=OLD.id;
END;
