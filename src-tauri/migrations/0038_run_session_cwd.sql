-- The folder an external Claude session was started in, when it is not the project folder: a
-- subfolder of the project, or a git worktree of its repository (`commands::session_scope`).
-- The CLI files a transcript under the folder it ran in, so a resume must run there to find it.
-- NULL: the project folder. Unrelated to `worktree_path`, which only ever holds a Conductor
-- worker's own worktree (one the app creates, restores and cleans up).
ALTER TABLE runs ADD COLUMN session_cwd TEXT;
