CREATE TABLE execution_nodes(id TEXT PRIMARY KEY,protocol INTEGER NOT NULL, enabled INTEGER NOT NULL DEFAULT 0);
CREATE TABLE goal_custody(goal_id TEXT PRIMARY KEY REFERENCES goals(id) ON DELETE CASCADE, epoch INTEGER NOT NULL,
 node_id TEXT NOT NULL,state TEXT NOT NULL CHECK(state IN ('local','frozen','away','incoming')), transfer_id TEXT UNIQUE);
CREATE TABLE goal_transfers(id TEXT PRIMARY KEY,goal_id TEXT NOT NULL,epoch INTEGER NOT NULL,peer TEXT NOT NULL,phase TEXT NOT NULL,
 approved_version INTEGER NOT NULL,recorded_at TEXT NOT NULL,UNIQUE(goal_id,epoch));
CREATE TABLE sync_receipts(transfer_id TEXT NOT NULL,seq INTEGER NOT NULL,receipt TEXT NOT NULL,PRIMARY KEY(transfer_id,seq));
CREATE TRIGGER custody_dispatch BEFORE UPDATE OF status ON tasks
 WHEN NEW.status='running' AND EXISTS(SELECT 1 FROM goal_custody WHERE goal_id=NEW.goal_id AND state<>'local')
 BEGIN SELECT RAISE(ABORT,'调度权已冻结或已交接'); END;
CREATE TRIGGER custody_edit BEFORE UPDATE ON goals
 WHEN EXISTS(SELECT 1 FROM goal_custody WHERE goal_id=OLD.id AND state<>'local')
 BEGIN SELECT RAISE(ABORT,'本机没有该目标的调度权'); END;
CREATE TRIGGER custody_delete BEFORE DELETE ON goals
 WHEN EXISTS(SELECT 1 FROM goal_custody WHERE goal_id=OLD.id AND state<>'local')
 BEGIN SELECT RAISE(ABORT,'请先核对交接结果'); END;
