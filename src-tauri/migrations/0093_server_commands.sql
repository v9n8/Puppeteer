-- What agents ran on a server through the `vps_run` MCP tool: written by sidecar-mcp
-- (lib/vps-log.mjs) after each call that reached ssh, read by commands::vps_server_commands.
-- `command` and `output_tail` are redacted and cut (4 KB / last 2 KB) before they are stored.
-- `exit_code` is NULL when ssh timed out, was stopped or could not start. Operational data: not
-- in the settings backup; purging a server deletes its rows; rows older than 30 days are pruned on
-- each write. No foreign key: a row outlives its Project and Session (shown as "—"), and the purge
-- deletes it explicitly.
CREATE TABLE server_commands (
    id TEXT PRIMARY KEY,
    server_id TEXT NOT NULL,
    project_id TEXT,
    run_id TEXT,
    source TEXT NOT NULL DEFAULT 'vps_run',
    command TEXT NOT NULL,
    exit_code INTEGER,
    ok INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    output_tail TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_server_commands_server_created ON server_commands(server_id, created_at);
-- The 30-day prune spans every server, so it needs an index of its own.
CREATE INDEX idx_server_commands_created ON server_commands(created_at);
