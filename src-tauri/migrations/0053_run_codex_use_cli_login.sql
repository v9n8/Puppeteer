-- Before the first turn, an explicit CLI login must bypass the project's
-- Codex account and the app default. Older runs keep their existing behavior.
ALTER TABLE runs ADD COLUMN codex_use_cli_login INTEGER NOT NULL DEFAULT 0;
