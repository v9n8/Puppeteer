-- The earlier transcript files of a session the Claude CLI continued in a new file
-- (a `continued-in` record at the end of the old file names the new session).
--
-- One row per EARLIER session of a run, oldest first (`seq` 0, 1, …). The newest
-- file stays on `runs.session_id` / `runs.transcript_path`, so a run without rows
-- reads one file as before. `transcript_path` is the copy seen when the row was
-- written; NULL means "look the session up in the transcript stores".
-- UNIQUE (run_id, session_id) stops two syncs racing to append the same session.
CREATE TABLE run_transcript_chain (
    run_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    session_id TEXT NOT NULL,
    transcript_path TEXT,
    added_at TEXT NOT NULL,
    PRIMARY KEY (run_id, seq),
    UNIQUE (run_id, session_id)
);

-- "Is this session an earlier part of some run?"
CREATE INDEX idx_run_transcript_chain_session ON run_transcript_chain(session_id);

-- A trigger rather than a foreign key, like 0008: it holds on a connection without
-- `foreign_keys` too, and also fires for runs a project's cascade deletes.
-- Sessions are not in backups (0014), so neither is their chain.
CREATE TRIGGER trg_runs_transcript_chain_delete AFTER DELETE ON runs BEGIN
    DELETE FROM run_transcript_chain WHERE run_id = old.id;
END;
