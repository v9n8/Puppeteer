-- Access level of a managed claude.ai connector: `full` (every tool) or `read`
-- (only the tools the connector marks read-only; the Claude sidecar enforces it).
-- Existing rows keep `full`, so nothing changes for a connector already in use;
-- a connector imported from now on is created `read` (mcp_discovery::import_sync).
ALTER TABLE mcp_servers ADD COLUMN connector_access TEXT NOT NULL DEFAULT 'full'
  CHECK (connector_access IN ('full', 'read'));
