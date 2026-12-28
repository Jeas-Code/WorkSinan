-- NULL preserves the approved daily policy of pre-v33 goals.
ALTER TABLE goals ADD COLUMN total_token_budget INTEGER
    CHECK(total_token_budget IS NULL OR total_token_budget > 0);
CREATE INDEX goal_budget_totals ON goal_budget_entries(goal_id, kind, units);
