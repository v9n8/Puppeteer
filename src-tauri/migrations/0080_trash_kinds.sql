-- Trash for eight more kinds (`trash_kinds`): notes, threads, schedules, MCP servers,
-- VPS servers, response styles, session flags and repositories.
--
-- `deleted_at` is the RFC 3339 time the row went to the Trash; NULL means live, so
-- every row already here stays live. Like 0009, a list filters `deleted_at IS NULL`
-- and a lookup by id does not, so a trashed row can still be restored or purged.
--
-- The UNIQUE indexes on a name or key become partial (`deleted_at IS NULL`): a row in
-- the Trash does not block a new live one with the same name, and a restore checks the
-- name in code instead. `mcp_servers.name` stays a column UNIQUE (it cannot be made
-- partial without rebuilding the table), so its create / rename checks the Trash in code.

ALTER TABLE notes ADD COLUMN deleted_at TEXT;
ALTER TABLE slack_threads ADD COLUMN deleted_at TEXT;
ALTER TABLE schedules ADD COLUMN deleted_at TEXT;
ALTER TABLE mcp_servers ADD COLUMN deleted_at TEXT;
ALTER TABLE servers ADD COLUMN deleted_at TEXT;
ALTER TABLE response_styles ADD COLUMN deleted_at TEXT;
ALTER TABLE session_flags ADD COLUMN deleted_at TEXT;
ALTER TABLE repos ADD COLUMN deleted_at TEXT;

CREATE INDEX idx_notes_deleted_at ON notes(deleted_at);
CREATE INDEX idx_slack_threads_deleted_at ON slack_threads(deleted_at);
CREATE INDEX idx_schedules_deleted_at ON schedules(deleted_at);
CREATE INDEX idx_mcp_servers_deleted_at ON mcp_servers(deleted_at);
CREATE INDEX idx_servers_deleted_at ON servers(deleted_at);
CREATE INDEX idx_response_styles_deleted_at ON response_styles(deleted_at);
CREATE INDEX idx_session_flags_deleted_at ON session_flags(deleted_at);
CREATE INDEX idx_repos_deleted_at ON repos(deleted_at);

-- Same names, columns and conditions as before (0011, 0023, 0001), plus `deleted_at IS NULL`.
DROP INDEX idx_response_styles_scope_name;
CREATE UNIQUE INDEX idx_response_styles_scope_name
    ON response_styles (IFNULL(project_id, ''), name COLLATE NOCASE) WHERE deleted_at IS NULL;

DROP INDEX idx_session_flags_scope_name;
CREATE UNIQUE INDEX idx_session_flags_scope_name
    ON session_flags (IFNULL(project_id, ''), name COLLATE NOCASE) WHERE deleted_at IS NULL;

DROP INDEX idx_session_flags_builtin_key;
CREATE UNIQUE INDEX idx_session_flags_builtin_key
    ON session_flags (builtin_key) WHERE builtin_key IS NOT NULL AND deleted_at IS NULL;

DROP INDEX idx_slack_threads_key;
CREATE UNIQUE INDEX idx_slack_threads_key
    ON slack_threads (channel_id, thread_ts)
    WHERE channel_id IS NOT NULL AND thread_ts IS NOT NULL AND deleted_at IS NULL;
