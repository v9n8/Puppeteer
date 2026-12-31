-- "Production — always ask": every command an agent runs on this server waits for the user's
-- approval, in every permission mode (sidecar/server-protection.mjs). Claude runs get the protected
-- list at spawn (runs::server_protection); Codex runs, which cannot ask, never get these servers.
-- 0 on every existing server: protection is opt-in.
ALTER TABLE servers ADD COLUMN protected INTEGER NOT NULL DEFAULT 0;
