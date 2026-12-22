-- Compare across models (TU-04): 2–4 sessions started together with one prompt,
-- each in its own worktree. NULL for every other run.
ALTER TABLE runs ADD COLUMN compare_group_id TEXT;
-- Why a member never ran (setup failure, start refusal); NULL once it started fine.
ALTER TABLE runs ADD COLUMN compare_error TEXT;
CREATE INDEX idx_runs_compare_group ON runs(compare_group_id) WHERE compare_group_id IS NOT NULL;
