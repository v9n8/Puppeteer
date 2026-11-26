-- When a session was archived (`commands::run_archive`): put away from History and the Board, not
-- deleted, still found by search. NULL = not archived. Independent of `deleted_at` (the Trash):
-- archiving never schedules a purge, and a trashed session keeps its stamp for when it comes back.
-- A conductor and the workers archived with it share one stamp, so unarchiving the conductor brings
-- back exactly that set.
ALTER TABLE runs ADD COLUMN archived_at TEXT;

CREATE INDEX idx_runs_archived_at ON runs(archived_at);
