-- An MCP server an agent proposed with the built-in `mcp_server_propose` tool
-- (sidecar-mcp/lib/mcp-propose.mjs): written turned off (`enabled = 0`), with env / header NAMES
-- only, and shown under Settings › MCP › Pending review until the user saves it, which clears
-- `proposed` (`update_mcp_server`). Unreviewed rows stay out of settings backups.
--   proposed         1 = proposed and not reviewed yet
--   proposed_run_id  the session that proposed it (no foreign key: the row outlives the session)
--   proposed_at      when it was proposed (RFC 3339)
ALTER TABLE mcp_servers ADD COLUMN proposed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN proposed_run_id TEXT;
ALTER TABLE mcp_servers ADD COLUMN proposed_at TEXT;
