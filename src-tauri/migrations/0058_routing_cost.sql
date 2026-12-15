-- Cost per accepted result (QO-08 cost, `runs::routing::cost`).
--
--   cost_usd:    cost-equivalent USD of this row's work (list price).
--   cost_source: 'ledger' (run_usage of a worker's span) | 'transcript' (a
--                Claude sub-agent's own transcript) | 'thread_usage' (a Codex
--                sub-agent thread's token usage) | 'tokens' (only a token
--                count known: not used by the rule) | NULL (not measured).
--   account_id:  the Claude or Codex account the work ran on, read when the
--                row closes.
--   rework_of:   id of the row this one redoes (a `[kind] rework:` call, an
--                escalation, a worker rework round).
--   judged_by:   id of the check row whose verdict set `judged`.
--
-- No index: chains are built in Rust from the rows of a 30-day window (a few
-- thousand at most).
ALTER TABLE routing_decisions ADD COLUMN cost_usd    REAL;
ALTER TABLE routing_decisions ADD COLUMN cost_source TEXT;
ALTER TABLE routing_decisions ADD COLUMN account_id  TEXT;
ALTER TABLE routing_decisions ADD COLUMN rework_of   TEXT;
ALTER TABLE routing_decisions ADD COLUMN judged_by   TEXT;
