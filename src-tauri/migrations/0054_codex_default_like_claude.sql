-- Codex accounts work like Claude's: the first account is the default and the
-- global ~/.codex login is no longer offered as a choice once an account exists.
-- An explicit "CLI login" pick (0053) has nothing left to point at, so it goes.
--
-- No index, trigger, view or constraint names this column, so SQLite can drop it.
ALTER TABLE runs DROP COLUMN codex_use_cli_login;

-- Accounts without a default (the ~/.codex login was it): the oldest one takes over.
UPDATE codex_accounts SET is_default = 1
WHERE id = (SELECT id FROM codex_accounts ORDER BY created_at LIMIT 1)
  AND NOT EXISTS (SELECT 1 FROM codex_accounts WHERE is_default = 1);
