-- UX-145: kind 'prompt' in run_quotes, a quote of one of the user's own prompts of the run.
-- `prompt_offset` is the byte offset of that prompt's `user` record in the run log, the
-- landmark bookmarks use too (the log is append-only; a Rewind cuts it, a fork copies its
-- head byte for byte). `start_offset`..`end_offset` are UTF-16 offsets into the text the
-- prompt's bubble renders as. NULL for every other kind.
ALTER TABLE run_quotes ADD COLUMN prompt_offset INTEGER;
