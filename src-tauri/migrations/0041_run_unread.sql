-- When the session became unread (UX-106): its turn ended while the user was not looking at it
-- (`runs::unread`). NULL = read. Kept here, not in the window, so the History dot and the Dock
-- badge survive a restart. Older sessions start out read: no backfill.
ALTER TABLE runs ADD COLUMN unread_at TEXT;
