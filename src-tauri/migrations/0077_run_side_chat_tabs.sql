-- Side chat tabs (SE-08): a main session may keep many open side chats, one per
-- tab of its panel, so 0064's one-open-side-chat rule goes. The plain partial
-- index keeps listing a session's open side chats quick.
DROP INDEX IF EXISTS idx_runs_open_side_chat;
CREATE INDEX idx_runs_open_side_chats ON runs(side_of_run_id)
  WHERE side_of_run_id IS NOT NULL AND archived_at IS NULL AND deleted_at IS NULL;
