-- Rewind takes back the conversation only and keeps no file snapshots, so the
-- snapshot table of 0006 becomes a plain turn ledger (`runs::turns`): one row
-- per prompt Puppeteer handed to the run while `sessions.rewind` was on.
--
--   status: 'turn' for rows written since; rows from the snapshot time keep
--           theirs as history ('ok' | 'skipped' | 'pruned'). A fork adds a
--           'pruned' row at its last kept turn so its numbering goes on after it.
--
-- The manifest, file and byte counts, workspace and skip reason only served the
-- file snapshots and nothing reads them. The table is rebuilt instead of
-- ALTER TABLE … DROP COLUMN, which needs a recent SQLite and fails on an
-- indexed column.
CREATE TABLE run_turns (
    id INTEGER PRIMARY KEY,
    run_id TEXT NOT NULL,
    turn INTEGER NOT NULL,          -- 1 for the first prompt, +1 per prompt after
    created_at TEXT NOT NULL,       -- RFC 3339, UTC, milliseconds
    status TEXT NOT NULL,
    UNIQUE (run_id, turn)
);
INSERT INTO run_turns (id, run_id, turn, created_at, status)
    SELECT id, run_id, turn, created_at, status FROM run_snapshots;

DROP TRIGGER trg_runs_snapshots_delete;
DROP TABLE run_snapshots;           -- idx_run_snapshots_manifest goes with it

-- A trigger rather than a foreign key, as in 0006.
CREATE TRIGGER trg_runs_turns_delete AFTER DELETE ON runs BEGIN
    DELETE FROM run_turns WHERE run_id = old.id;
END;
