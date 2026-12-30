-- Keep the two decisions separate: closing a work order does not settle the evidence.
ALTER TABLE kb_deliveries ADD COLUMN accepted_revision INTEGER;
ALTER TABLE kb_deliveries ADD COLUMN project TEXT;
ALTER TABLE kb_deliveries ADD COLUMN settled TEXT;
ALTER TABLE kb_deliveries ADD COLUMN settlement_note TEXT;
CREATE INDEX kb_open_receipts ON kb_deliveries(task,settled,accepted_revision);
CREATE TABLE kb_exports(
  receipt TEXT NOT NULL REFERENCES kb_deliveries(id),
  exported_at TEXT NOT NULL,
  manifest_hash TEXT NOT NULL,
  package TEXT NOT NULL UNIQUE
);
CREATE TABLE kb_web_evidence(
 site INTEGER NOT NULL, revision INTEGER NOT NULL, url TEXT NOT NULL, topic TEXT NOT NULL,
 published TEXT NOT NULL, fetched TEXT NOT NULL, content TEXT NOT NULL,
 PRIMARY KEY(site,revision)
);
CREATE TRIGGER kb_web_history AFTER UPDATE OF content ON kb_sites WHEN NEW.content IS NOT NULL BEGIN
 INSERT OR IGNORE INTO kb_web_evidence VALUES(NEW.id,NEW.revision,NEW.url,NEW.topic,NEW.published,NEW.checked,NEW.content);
END;
CREATE TABLE kb_fact_sources(
 fact TEXT PRIMARY KEY, version INTEGER NOT NULL REFERENCES kb_versions(id)
);
CREATE TRIGGER kb_fact_registered AFTER INSERT ON canonical_facts WHEN NEW.source_doc_id IS NOT NULL BEGIN
 INSERT OR REPLACE INTO kb_fact_sources SELECT NEW.id,id FROM kb_versions WHERE doc=NEW.source_doc_id ORDER BY id DESC LIMIT 1;
END;
CREATE TRIGGER kb_fact_changed AFTER UPDATE OF version,source_doc_id ON canonical_facts BEGIN
 DELETE FROM kb_fact_sources WHERE fact=NEW.id;
 INSERT OR REPLACE INTO kb_fact_sources SELECT NEW.id,id FROM kb_versions WHERE doc=NEW.source_doc_id ORDER BY id DESC LIMIT 1;
END;

CREATE TRIGGER kb_clear_old_run AFTER UPDATE OF status ON tasks WHEN NEW.status='todo' AND OLD.status<>'todo' BEGIN
 DELETE FROM kb_task_sources WHERE task=NEW.id;
END;
-- Old indexes may contain unreviewed clauses. Only invalidate on relevant changes.
CREATE TRIGGER kb_review_invalidate AFTER INSERT ON kb_reviews BEGIN
 DELETE FROM doc_embedding_chunks WHERE doc_id=(SELECT doc FROM kb_versions WHERE id=NEW.version);
 DELETE FROM doc_embeddings WHERE doc_id=(SELECT doc FROM kb_versions WHERE id=NEW.version);
END;
CREATE INDEX kb_vetted_sites ON kb_sites(enabled,expires);
CREATE INDEX kb_expiring ON kb_reviews(expires,version);
CREATE INDEX kb_conflicts_doc ON fact_candidates(source_doc_id,status);
CREATE INDEX kb_fact_doc ON canonical_facts(source_doc_id,status);
CREATE TRIGGER kb_expire_on_rebind AFTER UPDATE OF folder,path ON kb_sources
WHEN OLD.folder<>NEW.folder OR OLD.path<>NEW.path BEGIN
 INSERT INTO kb_reviews(version,line,decision,note,expires,actor,created)
 VALUES(NEW.imported,0,'pending','更换来源，需重新核实','','本地检测',datetime('now','localtime'));
END;
