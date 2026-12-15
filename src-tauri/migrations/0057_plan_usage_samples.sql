-- Plan-window history for the cost calibration (QO-08 cost, `runs::plan_usage_samples`).
-- One row per window with a % of every accepted plan-usage snapshot (Claude `plan_usage[:<id>]`,
-- Codex `plan_usage_codex[:<id>]`). account_id NULL = the shared / legacy login of that engine.
--   window: 'five_hour' | 'seven_day' | 'seven_day_opus' | 'seven_day_sonnet'.
--   source: Claude origin 'run' | 'run_init' | 'run_event' | 'probe'; Codex 'codex'.
-- Local only: never in the settings backup or the run archive. Rows > 45 days are deleted at startup.
CREATE TABLE plan_usage_samples (
    id          INTEGER PRIMARY KEY,
    engine      TEXT NOT NULL,
    account_id  TEXT,
    window      TEXT NOT NULL,
    utilization REAL NOT NULL,
    resets_at   TEXT,
    fetched_at  TEXT NOT NULL,
    source      TEXT NOT NULL,
    run_id      TEXT
);
CREATE INDEX idx_plan_usage_samples_key ON plan_usage_samples(engine, account_id, window, fetched_at);
