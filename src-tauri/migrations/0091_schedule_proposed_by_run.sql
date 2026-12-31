-- The Session whose agent proposed a schedule (`schedule_propose`, sidecar-mcp/lib/schedule-tools.mjs):
-- the proposal card links to it. No foreign key, like `mcp_servers.proposed_run_id`: the schedule
-- outlives the Session, and a merge of Sessions repoints it (`commands::session_merge`).
-- NULL on a schedule made in the app, on an old proposal, or when the MCP server had no run id.
-- ADD COLUMN only: rebuilding `schedules` would cascade-delete every `schedule_firings` row.
ALTER TABLE schedules ADD COLUMN proposed_by_run_id TEXT;
