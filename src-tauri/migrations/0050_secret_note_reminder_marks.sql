-- Secret note reminders (RV-24): the "already reminded" marks of secret notes
-- outlive a restart. A mark is only hex(sha256(note id + "\n" + deadline key)):
-- no title, content or plain id / deadline of a sealed note reaches this table.
CREATE TABLE secret_note_reminder_marks (
    mark_key TEXT PRIMARY KEY,
    created_at TEXT NOT NULL
);

-- One row: the last date a secret deadline not yet reminded falls on, so a
-- start with the vault locked can say "deadlines are waiting" once. No id, no title.
CREATE TABLE secret_note_reminder_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    waiting_until TEXT
);
