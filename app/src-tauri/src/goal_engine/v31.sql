CREATE TABLE metric_observations(objective_id TEXT NOT NULL REFERENCES goal_objectives(id) ON DELETE CASCADE,
 day TEXT NOT NULL,revision INTEGER NOT NULL, evidence_id TEXT NOT NULL REFERENCES goal_evidence(id) ON DELETE CASCADE,
 value REAL NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY(objective_id,day,revision),UNIQUE(evidence_id));
CREATE TABLE operation_periods(objective_id TEXT NOT NULL REFERENCES goal_objectives(id) ON DELETE CASCADE,
 day TEXT NOT NULL,task_id TEXT NOT NULL UNIQUE,PRIMARY KEY(objective_id,day));
CREATE TABLE scoped_facts (
 id TEXT PRIMARY KEY, subject_key TEXT NOT NULL, predicate TEXT NOT NULL DEFAULT '', fact_value TEXT NOT NULL,
 source_doc_id TEXT, source_rel_path TEXT NOT NULL DEFAULT '', source_quote TEXT NOT NULL DEFAULT '',
 version INTEGER NOT NULL DEFAULT 1, status TEXT NOT NULL DEFAULT 'active' CHECK(status IN ('active','superseded','archived')),
 approved_by TEXT NOT NULL DEFAULT '', work_dir TEXT, created_at DATETIME NOT NULL, updated_at DATETIME NOT NULL, goal_id TEXT
);
INSERT INTO scoped_facts SELECT id,subject_key,predicate,fact_value,source_doc_id,source_rel_path,source_quote,version,status,approved_by,work_dir,created_at,updated_at,goal_id FROM canonical_facts;
DROP TABLE canonical_facts;
ALTER TABLE scoped_facts RENAME TO canonical_facts;
CREATE UNIQUE INDEX canonical_scoped_key ON canonical_facts(IFNULL(goal_id,''),subject_key);
CREATE INDEX idx_canonical_facts_status ON canonical_facts(status,updated_at DESC);
CREATE INDEX idx_canonical_facts_workdir ON canonical_facts(work_dir,status);
CREATE INDEX idx_canonical_facts_goal ON canonical_facts(goal_id,status);
