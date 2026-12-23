-- Public deadline reminders of secret notes: only for a note whose owner turned it on, so the
-- reminder can fire while the vault is locked. A row is an opaque handle (sha256 of a fixed prefix +
-- the note id) and the deadline, nothing else. Local to this device: rebuilt from the sealed notes on
-- every vault read, never backed up or synced.
CREATE TABLE secret_note_public_reminders (
    handle TEXT PRIMARY KEY,
    due_date TEXT NOT NULL,
    due_time TEXT
);
