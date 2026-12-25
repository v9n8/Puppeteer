-- A project's own Claude settings (.claude/settings.json, .claude/settings.local.json) can
-- approve tools, set env and run hooks or helper commands. A run applies them only after
-- the user approved that exact content (sha256 of the normalised files, runs::project_trust);
-- an edit asks again. Without an approved row a run starts with
-- CLAUDE_CODE_IGNORE_PERSISTED_TRUST, so the CLI ignores those files.
-- Not part of the settings backup (commands/settings_backup.rs lists what travels): after a
-- restore, or on another machine, the user is asked again, which is the safe behaviour.
CREATE TABLE project_settings_trust (
  project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
  content_hash TEXT NOT NULL,
  approved_at TEXT NOT NULL
);
