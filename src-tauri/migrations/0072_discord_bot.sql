-- The Discord bot the user added (Settings > Channels > Discord), read only.
-- At most one row: a new token replaces the bot. The token is never here: it
-- lives in the OS secret store. Threads are written only by the thread job.
CREATE TABLE discord_bots (
  id TEXT PRIMARY KEY,        -- bot user id (snowflake as text)
  name TEXT NOT NULL,         -- global_name, else username
  guild_count INTEGER,        -- servers seen at the last check; 200 means "200+"
  intent_on INTEGER,          -- Message Content intent: 1 / 0; NULL = unknown
  last_error TEXT,            -- an error code only, never text from Discord
  checked_at TEXT,
  added_at TEXT NOT NULL
);
