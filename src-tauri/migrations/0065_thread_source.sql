-- Threads from several sources (DV-91): each row says where it came from
-- (`slack` for every row stored so far; Telegram / Discord rows use their own
-- id prefixes, so the (channel_id, thread_ts) key stays unique) and whether it
-- is translated (every existing row keeps being translated).
ALTER TABLE slack_threads ADD COLUMN source TEXT NOT NULL DEFAULT 'slack';
ALTER TABLE slack_threads ADD COLUMN translate INTEGER NOT NULL DEFAULT 1;
CREATE INDEX IF NOT EXISTS idx_slack_threads_source ON slack_threads(source);

-- The token's own user is kept per (team, user): two tokens of one workspace
-- belong to two people. Old rows are copied as they are.
DROP TABLE IF EXISTS slack_identities_new;
CREATE TABLE slack_identities_new (
  team_id    TEXT NOT NULL,
  user_id    TEXT NOT NULL,
  fetched_at TEXT NOT NULL,
  PRIMARY KEY (team_id, user_id)
);
INSERT OR IGNORE INTO slack_identities_new (team_id, user_id, fetched_at)
  SELECT team_id, user_id, fetched_at FROM slack_identities;
DROP TABLE slack_identities;
ALTER TABLE slack_identities_new RENAME TO slack_identities;
