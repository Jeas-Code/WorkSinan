-- Identity is independent of paths. Retain the actual evidence even after the editor's
-- rotating history has expired. A deleted document cannot be served by its old ID.
CREATE TABLE kb_versions(
 id INTEGER PRIMARY KEY, doc TEXT NOT NULL, body TEXT NOT NULL, created TEXT NOT NULL,
 project TEXT, origin TEXT NOT NULL DEFAULT '', source_hash TEXT NOT NULL DEFAULT ''
);
CREATE INDEX kb_history ON kb_versions(doc,id DESC);
INSERT INTO kb_versions(doc,body,created,project)
 SELECT id,coalesce(body,''),coalesce(updated_at,''),project_id FROM documents;
CREATE TABLE kb_sources(
 doc TEXT PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE, folder TEXT NOT NULL,
 path TEXT NOT NULL, imported INTEGER NOT NULL, fault TEXT NOT NULL DEFAULT '', manual INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX kb_watched ON kb_sources(folder,path);
INSERT INTO kb_sources(doc,folder,path,imported)
 SELECT d.id,w.folder_id,w.source_path,v.id FROM documents d JOIN kb_versions v ON v.doc=d.id
 JOIN watch_folder_records w ON w.target_rel_path=d.rel_path WHERE w.status IN ('imported','updated')
 GROUP BY d.id HAVING count(*)=1;
UPDATE kb_versions SET origin=s.path, source_hash=w.content_hash FROM kb_sources s JOIN watch_folder_records w
 ON w.source_path=s.path AND w.folder_id=s.folder WHERE s.doc=kb_versions.doc;
CREATE TABLE kb_reviews(
 id INTEGER PRIMARY KEY, version INTEGER NOT NULL REFERENCES kb_versions(id),
 line INTEGER NOT NULL, decision TEXT NOT NULL CHECK(decision IN ('confirmed','pending','rejected','auto')),
 note TEXT NOT NULL, expires TEXT NOT NULL, actor TEXT NOT NULL,
 evidence INTEGER REFERENCES kb_versions(id), resource INTEGER, created TEXT NOT NULL
);
CREATE INDEX kb_decisions ON kb_reviews(version,line,id DESC);
CREATE TABLE kb_links(
 child INTEGER NOT NULL REFERENCES kb_versions(id), line INTEGER NOT NULL,
 parent INTEGER NOT NULL REFERENCES kb_versions(id), parent_line INTEGER NOT NULL,
 PRIMARY KEY(child,line,parent,parent_line)
);
CREATE INDEX kb_dependents ON kb_links(parent,parent_line);
CREATE TABLE kb_sites(
 id INTEGER PRIMARY KEY AUTOINCREMENT, url TEXT UNIQUE NOT NULL, topic TEXT NOT NULL, expires TEXT NOT NULL,
 enabled INTEGER NOT NULL DEFAULT 1, checked TEXT, content TEXT, published TEXT NOT NULL,
 revision INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE kb_checks(
 id INTEGER PRIMARY KEY, version INTEGER NOT NULL, line INTEGER NOT NULL, policy TEXT NOT NULL,
 result TEXT NOT NULL, created TEXT NOT NULL, UNIQUE(version,line,policy)
);
CREATE TABLE kb_deliveries(
 id TEXT PRIMARY KEY, task TEXT NOT NULL, revision INTEGER NOT NULL, choice TEXT NOT NULL,
 limitations TEXT NOT NULL, files TEXT NOT NULL, evidence TEXT NOT NULL, followup TEXT,
 created TEXT NOT NULL, UNIQUE(task,revision)
);
CREATE TABLE kb_task_sources(
 task TEXT NOT NULL, doc TEXT NOT NULL, version INTEGER NOT NULL, project TEXT,
 PRIMARY KEY(task,doc)
);
CREATE TABLE kb_fact_version(candidate TEXT PRIMARY KEY, version INTEGER NOT NULL);
CREATE TRIGGER kb_new AFTER INSERT ON documents BEGIN
 INSERT INTO kb_versions(doc,body,created,project) VALUES(NEW.id,coalesce(NEW.body,''),coalesce(NEW.updated_at,''),NEW.project_id);
END;
CREATE TRIGGER kb_change AFTER UPDATE OF body,project_id ON documents
WHEN NEW.body IS NOT OLD.body OR NEW.project_id IS NOT OLD.project_id BEGIN
 INSERT INTO kb_versions(doc,body,created,project) VALUES(NEW.id,coalesce(NEW.body,''),coalesce(NEW.updated_at,''),NEW.project_id);
 DELETE FROM doc_embedding_chunks WHERE doc_id=NEW.id;
 DELETE FROM doc_embeddings WHERE doc_id=NEW.id;
END;
CREATE TRIGGER kb_renamed AFTER UPDATE OF rel_path ON documents WHEN OLD.rel_path<>NEW.rel_path BEGIN
 UPDATE watch_folder_records SET target_rel_path=NEW.rel_path WHERE target_rel_path=OLD.rel_path;
END;
CREATE TRIGGER kb_origin_removed BEFORE DELETE ON watch_folders BEGIN
 UPDATE kb_sources SET fault='监控授权已撤销' WHERE folder=OLD.id;
END;
CREATE TRIGGER kb_candidate AFTER INSERT ON fact_candidates WHEN NEW.source_doc_id IS NOT NULL BEGIN
 INSERT INTO kb_fact_version(candidate,version) SELECT NEW.id,id FROM kb_versions WHERE doc=NEW.source_doc_id ORDER BY id DESC LIMIT 1;
END;
CREATE TRIGGER kb_failed AFTER UPDATE ON watch_folder_records WHEN NEW.status='failed' BEGIN
 UPDATE kb_sources SET fault='解析失败，请重试' WHERE folder=NEW.folder_id AND path=NEW.source_path;
END;
CREATE TRIGGER kb_binding_changed AFTER UPDATE OF path,enabled ON watch_folders
 WHEN OLD.path<>NEW.path OR NEW.enabled=0 BEGIN
 UPDATE kb_sources SET fault='监控授权已变更' WHERE folder=OLD.id;
END;
CREATE INDEX kb_doc_review ON kb_reviews(evidence);
CREATE TABLE kb_authority(doc TEXT PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE, version INTEGER NOT NULL);
ALTER TABLE kb_reviews ADD COLUMN resource_revision INTEGER;
ALTER TABLE kb_sources ADD COLUMN raw_digest TEXT NOT NULL DEFAULT '';
