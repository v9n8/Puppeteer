-- Re-index every run for cross-session search (`commands::session_search`): a slash
-- command's wrapper is now indexed as the prompt `/name args` it shows as
-- (`transcript_lines::shown_command_text`), not as its tags' contents with the
-- transcript's line breaks, so a search for the text on screen finds it.
--
-- A growing log only appends records past the last indexed one, so old rows would
-- keep the old text. Forgetting what each run was indexed from makes the startup
-- catch-up rebuild every run whole; the old rows stay searchable until then.

DELETE FROM session_search_runs;
