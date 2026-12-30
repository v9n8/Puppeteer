-- The Inbox API (a loopback HTTP server for the Chrome extension) is removed from the app, so
-- nothing reads its switch or its bearer token any more. Delete both rows and the feature-prop
-- row: the token was stored as plain text and must not stay in the database. Data only.
DELETE FROM settings WHERE key IN ('inbox_api_token', 'inbox_api_enabled', 'feature.integrations.inbox_api');
