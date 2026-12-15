-- Strong signals for model routing (QO-08, `runs::routing::judge`).
--
--   verdict:  this row's own last `Verdict:` line, 'pass' | 'fail' (a check
--             sub-agent that said one; NULL otherwise).
--   judged:   a later check's verdict attributed to this row, 'pass' | 'fail'
--             (sub-agent `implement` rows of the same run only).
--   reworked: 1 once the same kind of work was sent back for a rework.
--   feedback: the user's rating, -1 | 1 (NULL = none; written by the result
--             cards' buttons).
--
-- The run_id index the attribution looks up by already exists (0026).
ALTER TABLE routing_decisions ADD COLUMN verdict  TEXT;
ALTER TABLE routing_decisions ADD COLUMN judged   TEXT;
ALTER TABLE routing_decisions ADD COLUMN reworked INTEGER NOT NULL DEFAULT 0;
ALTER TABLE routing_decisions ADD COLUMN feedback INTEGER;
