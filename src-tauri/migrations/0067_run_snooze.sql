-- Snooze a session (TU-11): the session is set aside until this time, then it
-- comes back unread with a notification. NULL = not snoozed. Always stored as
-- RFC 3339 UTC to the second ("YYYY-MM-DDTHH:MM:SSZ"), so the due check can
-- compare it with now as a string.
ALTER TABLE runs ADD COLUMN snoozed_until TEXT;
CREATE INDEX idx_runs_snoozed_until ON runs(snoozed_until) WHERE snoozed_until IS NOT NULL;
