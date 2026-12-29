-- v40: CustomPlaybook 结构化 SOP 扩展（多变量、验收清单、反例库、来源溯源与复用通过率统计）
ALTER TABLE custom_playbooks
    ADD COLUMN input_vars_json TEXT NOT NULL DEFAULT '[]';

ALTER TABLE custom_playbooks
    ADD COLUMN checklist_json TEXT NOT NULL DEFAULT '[]';

ALTER TABLE custom_playbooks
    ADD COLUMN anti_patterns_json TEXT NOT NULL DEFAULT '[]';

ALTER TABLE custom_playbooks
    ADD COLUMN source_kind TEXT
        CHECK(source_kind IS NULL OR source_kind IN ('task','pipeline_batch','chat_group','manual','mcp_proposal'));

ALTER TABLE custom_playbooks
    ADD COLUMN source_refs_json TEXT NOT NULL DEFAULT '[]';

ALTER TABLE custom_playbooks
    ADD COLUMN run_count INTEGER NOT NULL DEFAULT 0;

ALTER TABLE custom_playbooks
    ADD COLUMN pass_count INTEGER NOT NULL DEFAULT 0;

ALTER TABLE tasks
    ADD COLUMN source_playbook_id TEXT;

CREATE INDEX IF NOT EXISTS idx_tasks_source_playbook
    ON tasks(source_playbook_id, status);

CREATE INDEX IF NOT EXISTS idx_custom_playbooks_source
    ON custom_playbooks(source_kind, updated_at DESC);
