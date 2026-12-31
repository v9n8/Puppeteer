-- The Threads module (Slack / Telegram / Discord thread reader, its chat bots and its
-- fetch / translate queue) is removed: chats are read through MCP servers now. Its data
-- is dropped, not moved.
--
-- Children before their parents (they reference them); the indexes go with their
-- tables. No view or trigger names these tables or the column.

DROP TABLE IF EXISTS slack_thread_runs;
DROP TABLE IF EXISTS slack_messages;
DROP TABLE IF EXISTS slack_files;
DROP TABLE IF EXISTS slack_threads;
DROP TABLE IF EXISTS slack_users;
DROP TABLE IF EXISTS slack_channels;
DROP TABLE IF EXISTS slack_legacy_orphans;
DROP TABLE IF EXISTS slack_identities;
DROP TABLE IF EXISTS telegram_bot_messages;
DROP TABLE IF EXISTS telegram_bot_chats;
DROP TABLE IF EXISTS telegram_bots;
DROP TABLE IF EXISTS discord_bots;

-- The per-project Slack DM opt-in (0032).
ALTER TABLE projects DROP COLUMN slack_dm_read;

-- The Threads switches and settings. GLOB, not LIKE: `_` is a LIKE wildcard, while GLOB
-- matches `.` and `_` literally (and case-sensitively).
DELETE FROM settings
 WHERE key IN (
       'feature.integrations.slack',
       'feature.integrations.telegram',
       'feature.integrations.discord',
       'slack_dm_read'
    )
    OR key GLOB 'threads.translate_default.*';
