-- Telegram bots the user added (Settings > Channels > Telegram Bot), the group
-- chats each bot has seen, and a 30-day buffer of the watched chats' messages.
-- The token is never here: it lives in the OS secret store. Threads are still
-- written only by the thread job (slack_threads / slack_messages).

CREATE TABLE telegram_bots (
  id TEXT PRIMARY KEY,                 -- numeric bot id (getMe.id) as text
  username TEXT NOT NULL,
  added_at TEXT NOT NULL,
  next_offset INTEGER NOT NULL DEFAULT 0,
  last_update_at TEXT,                 -- last batch that carried an update
  last_ok_poll_at TEXT,                -- last successful getUpdates (gap rule)
  last_error TEXT,                     -- an error code only, never text with a URL or token
  stopped INTEGER NOT NULL DEFAULT 0   -- 1 after a revoked token, until Validate or a new token
);

CREATE TABLE telegram_bot_chats (
  bot_id TEXT NOT NULL REFERENCES telegram_bots(id) ON DELETE CASCADE,
  chat_id INTEGER NOT NULL,            -- Bot API id (-100... for a supergroup)
  peer TEXT NOT NULL,                  -- id as in t.me/c/<peer> links and tg:<peer> thread keys
  title TEXT NOT NULL DEFAULT '',
  username TEXT,
  is_forum INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'watched', 'ignored')),
  watched_at INTEGER,                  -- unix seconds; messages dated from it on are kept
  left_at TEXT,
  gap_until TEXT,
  PRIMARY KEY (bot_id, chat_id)
);

CREATE INDEX idx_telegram_bot_chats_peer ON telegram_bot_chats(peer);

CREATE TABLE telegram_bot_messages (
  bot_id TEXT NOT NULL,
  chat_id INTEGER NOT NULL,
  message_id INTEGER NOT NULL,
  topic_id INTEGER,
  reply_to INTEGER,
  date INTEGER NOT NULL,
  edit_date INTEGER,
  from_id TEXT,
  from_name TEXT,
  text_mrkdwn TEXT NOT NULL DEFAULT '',
  service INTEGER NOT NULL DEFAULT 0,  -- 1: "topic created" (text = the topic name)
  received_at TEXT NOT NULL,
  PRIMARY KEY (bot_id, chat_id, message_id),
  FOREIGN KEY (bot_id, chat_id) REFERENCES telegram_bot_chats(bot_id, chat_id) ON DELETE CASCADE
);

CREATE INDEX idx_telegram_bot_messages_date ON telegram_bot_messages(date);
