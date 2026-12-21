-- Origin marker (UX-174): 1 = the session was mirrored in from outside the app
-- (Claude Code / Codex CLI or app, "Sync sessions"); History shows an icon for it.
-- Only the mirror import writes 1 and nothing clears it, so a mirrored session
-- continued in the app keeps it, and an app session continued in a CLI stays 0.
-- Sessions are not in backups (0014), so neither is this.
ALTER TABLE runs ADD COLUMN mirrored INTEGER NOT NULL DEFAULT 0;

-- Old rows: the mirror import stamps started_at = created_at; no other session
-- path does except a fork, which forked_at (never cleared) rules out. A mirrored
-- session already resumed in the app had started_at overwritten and stays 0.
UPDATE runs SET mirrored = 1
 WHERE type = 'session' AND started_at IS NOT NULL AND started_at = created_at AND forked_at IS NULL;
