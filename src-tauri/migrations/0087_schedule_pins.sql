-- What a schedule runs with besides its engine (`schedules::pins`). NULL = follow the
-- Project, then the app default.
-- account_id: an id of claude_accounts or codex_accounts, per `engine`. No foreign key:
-- one column for two tables; deleting an account clears it in the same transaction.
ALTER TABLE schedules ADD COLUMN account_id TEXT;
-- model: a model id of `engine`; one that is no longer usable is replaced when it fires.
ALTER TABLE schedules ADD COLUMN model TEXT;
-- effort: low | medium | high | xhigh | max; lowered when it fires if the model does not take it.
ALTER TABLE schedules ADD COLUMN effort TEXT;

-- The engine is an identity: a saved schedule keeps the one it ran on instead of following
-- a later change of the default. The value is what `session_defaults::default_engine` gave
-- at fire time (the Project's override, else the app setting, else claude). Proposals keep
-- NULL until they are reviewed. Only columns are added and values set: rebuilding the
-- table would cascade-delete the rows that reference it.
UPDATE schedules SET engine = COALESCE(
    (SELECT p.default_engine_override FROM projects p
      WHERE p.id = schedules.project_id AND p.default_engine_override IN ('claude', 'codex')),
    (SELECT TRIM(s.value) FROM settings s
      WHERE s.key = 'default_engine' AND TRIM(s.value) IN ('claude', 'codex')),
    'claude')
WHERE (engine IS NULL OR TRIM(engine) = '') AND proposed = 0;
