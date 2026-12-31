-- Push devices: keep why a device stopped getting notifications.
--
-- last_error / last_error_at: the last failed send (a short reason, never the endpoint),
-- cleared by the next delivery. removed_reason: set when the Host removed the device on its
-- own ('gone' = the push service answered 404 / 410, 'unauthorized' = it refused our key
-- 3 times in a row). Such a row is a tombstone (removed_at set): never sent to, listed on
-- the desktop for 7 days, deleted after 30. removed_at set with a NULL reason keeps meaning
-- "removed on the desktop". Existing rows get NULLs, so their meaning does not change.

ALTER TABLE remote_push_subscriptions ADD COLUMN last_error TEXT;
ALTER TABLE remote_push_subscriptions ADD COLUMN last_error_at TEXT;
ALTER TABLE remote_push_subscriptions ADD COLUMN removed_reason TEXT
    CHECK (removed_reason IN ('gone', 'unauthorized'));
