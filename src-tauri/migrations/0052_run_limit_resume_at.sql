-- TR-06: when to continue a session its plan quota blocked ("Continue where you left off.").
-- `limit_resume_at` is the detected reset instant (ISO 8601 UTC) the timer fires a minute after;
-- NULL = not armed. Cleared before the send, on any send to the run, an archive or Cancel.
-- Local state only: never in the settings backup or the run archive backup.
ALTER TABLE runs ADD COLUMN limit_resume_at TEXT;
CREATE INDEX idx_runs_limit_resume_at ON runs(limit_resume_at) WHERE limit_resume_at IS NOT NULL;
-- The permission mode the run last ran in, pinned with the arm: the continue resumes in it, never in the
-- project or global default (which may be wider). NULL with an arm: not known, the fire is a loud skip.
ALTER TABLE runs ADD COLUMN limit_resume_mode TEXT;
