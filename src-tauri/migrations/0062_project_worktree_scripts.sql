-- Worktree setup / cleanup commands per project (`conductor::worktree_scripts`). Stored here,
-- never read from the user's repo: a cloned repo cannot make the app run anything.
--
-- use_shell = 0: `program` is one argv token and `args_json` its arguments (a JSON array of
-- strings). use_shell = 1: `program` is the whole command line for `sh -c` / `pwsh -Command`
-- and `args_json` is '[]'. Rows go with their project when the project row is purged.
CREATE TABLE project_worktree_scripts (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    phase TEXT NOT NULL CHECK (phase IN ('setup', 'cleanup')),
    position INTEGER NOT NULL,
    program TEXT NOT NULL,
    args_json TEXT NOT NULL DEFAULT '[]',
    use_shell INTEGER NOT NULL DEFAULT 0,
    timeout_s INTEGER NOT NULL,
    ignore_error INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    UNIQUE (project_id, phase, position)
);
