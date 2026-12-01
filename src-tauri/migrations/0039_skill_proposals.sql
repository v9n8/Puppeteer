-- A change to a library skill that an agent asked for in a turn nobody watches
-- (sidecar-mcp/lib/skill-proposals.mjs): instead of writing the skill, the five
-- skill write tools park the call here until the user approves it under
-- Library › Skills › Pending approval (`skill_proposal_approve` applies it with the
-- same write path as a watched turn) or rejects it (the row goes). At most 10 wait.
-- Not in settings backups.
--   action       create | update | delete | write_file | delete_file
--   skill_id     the skill it changes (NULL for create; no foreign key: approve
--                re-checks it, and a skill deleted meanwhile fails the approve)
--   name, description, target, path, content
--                the tool's arguments as the agent sent them (NULL = not sent)
--   run_id       the session that asked (no foreign key: the row outlives it)
--   created_at   RFC 3339
CREATE TABLE skill_proposals (
    id          TEXT PRIMARY KEY,
    action      TEXT NOT NULL,
    skill_id    TEXT,
    name        TEXT,
    description TEXT,
    target      TEXT,
    path        TEXT,
    content     TEXT,
    run_id      TEXT,
    created_at  TEXT NOT NULL
);

-- 1 = the session's start was unattended (a schedule fired it, or Remote Control
-- started it): its skill writes become proposals. Set by `start_run` on every
-- fresh start; a resume keeps the value its start set.
ALTER TABLE runs ADD COLUMN unattended INTEGER NOT NULL DEFAULT 0;
