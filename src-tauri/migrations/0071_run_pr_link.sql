-- Auto-set Done on sessions whose PR merged (TU-12, `pr_inbox::auto_done`).
--
-- When the run's flag last changed, by any writer (the app, the phone / MCP tool,
-- a flags restore, a flag deletion): RFC 3339 UTC to the second. NULL = not
-- changed since this migration (unknown). Auto-Done never overrides a flag the
-- user set after the PR was opened.
ALTER TABLE runs ADD COLUMN flag_set_at TEXT;
-- The branch a session's last turn ended on (kept on a detached HEAD).
ALTER TABLE runs ADD COLUMN git_branch TEXT;
-- A session's GitHub PR: `owner/repo` (as soon as the branch's tracked repo is
-- known), then its number and URL (once the PR is found, or created in the app).
ALTER TABLE runs ADD COLUMN pr_repo TEXT;
ALTER TABLE runs ADD COLUMN pr_number INTEGER;
ALTER TABLE runs ADD COLUMN pr_url TEXT;

-- A trigger, so every writer stamps the time without knowing about it. Writing
-- the same flag again does not count as a change.
CREATE TRIGGER trg_runs_flag_set_at AFTER UPDATE OF flag_id ON runs
WHEN OLD.flag_id IS NOT NEW.flag_id
BEGIN
    UPDATE runs SET flag_set_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = NEW.id;
END;
