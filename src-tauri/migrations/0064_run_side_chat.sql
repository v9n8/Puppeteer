-- Side chat (TU-09): a hidden fork of a session, asked beside it in a panel.
-- `side_of_run_id` names the main session; non-NULL keeps the run out of every
-- run list (History, Board, unread, search, phone, MCP). "Keep as session"
-- clears it. No foreign key: ON DELETE SET NULL would reveal the side chat in
-- History once its main session is purged.
ALTER TABLE runs ADD COLUMN side_of_run_id TEXT;
-- Bytes of the main log copied into the side chat: its own turns start there.
ALTER TABLE runs ADD COLUMN side_from INTEGER;

-- At most one open side chat per main session (closing one archives it).
CREATE UNIQUE INDEX idx_runs_open_side_chat ON runs(side_of_run_id)
  WHERE side_of_run_id IS NOT NULL AND archived_at IS NULL AND deleted_at IS NULL;
