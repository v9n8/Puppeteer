-- A project's History (commands/github.rs `list_runs_inner`) and the unread list
-- (runs/unread.rs `list_unread`) searched `runs` through unrelated indexes. Not on
-- the ORDER BY: History sorts by a COALESCE, which no index can serve.
CREATE INDEX idx_runs_project ON runs(project_id, deleted_at);
CREATE INDEX idx_runs_unread ON runs(unread_at) WHERE unread_at IS NOT NULL;
