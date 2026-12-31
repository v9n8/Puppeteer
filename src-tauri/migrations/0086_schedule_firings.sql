-- Run history of schedules (`schedules::firings`): one row per slot a tick fired, skipped or
-- failed to start, per "Run now" press, and per slot the catch-up policy records as missed.
-- Log data: not in backup, nothing rebuilds it, nothing is backfilled from `schedules.last_*`.
-- The 100 newest rows per schedule (by slot) are kept; older ones are pruned on write.
-- Kept while the schedule is in the Trash; a purge (also a project purge cascading to its
-- schedules) drops them by the foreign key. So `schedules` must never be rebuilt by a later
-- migration (copy + DROP TABLE): the drop would erase all history through the cascade.
-- `run_id` has no foreign key: runs are deleted by several paths and the id of the run that
-- blocked a skip must stay; the query hides a run that is gone or in the Trash.
CREATE TABLE schedule_firings (
    id INTEGER PRIMARY KEY,
    schedule_id TEXT NOT NULL REFERENCES schedules(id) ON DELETE CASCADE,
    slot_at TEXT NOT NULL,          -- RFC 3339 UTC (`schedules::stamp`); a press: the press time
    fired_at TEXT,                  -- NULL for 'missed'
    trigger TEXT NOT NULL,          -- 'on_time' | 'catch_up' | 'manual'
    status TEXT NOT NULL,           -- 'started' | 'skipped' | 'error' | 'missed'
    run_id TEXT,                    -- started: the new run; skipped: the run that blocked it
    engine TEXT,
    message_code TEXT,
    message TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_schedule_firings_schedule_slot ON schedule_firings(schedule_id, slot_at DESC);
CREATE INDEX idx_schedule_firings_slot ON schedule_firings(slot_at DESC);
