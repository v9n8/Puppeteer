-- Compare across models (TU-04, 0066) is removed from the app, so nothing reads or
-- writes a run's compare group or start error any more. The feature never shipped in
-- a release, so the columns are dropped outright; a former member stays an ordinary
-- session (its worktree, archive state and model are kept).
--
-- SQLite cannot drop an indexed column, so the partial index goes first. No trigger,
-- view or constraint names these columns.
DROP INDEX IF EXISTS idx_runs_compare_group;
ALTER TABLE runs DROP COLUMN compare_group_id;
ALTER TABLE runs DROP COLUMN compare_error;
