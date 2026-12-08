-- NT-01: work fields of a note. All nullable: an old row reads as "not a task",
-- no deadline, no priority. Formats ('YYYY-MM-DD', 'HH:mm', time needs date) are
-- checked by every writer (src-tauri/src/note_work.rs, sidecar-mcp/lib/note-fields.mjs);
-- the CHECKs guard the two enumerations.
ALTER TABLE notes ADD COLUMN due_date TEXT;
ALTER TABLE notes ADD COLUMN due_time TEXT;
ALTER TABLE notes ADD COLUMN priority INTEGER CHECK (priority IS NULL OR priority IN (1, 2, 3));
ALTER TABLE notes ADD COLUMN status TEXT CHECK (status IS NULL OR status IN ('todo', 'in_progress', 'done'));
-- The deadline already reminded ('YYYY-MM-DD' or 'YYYY-MM-DD HH:mm'); local only, never exported.
ALTER TABLE notes ADD COLUMN reminded_for TEXT;
CREATE INDEX idx_notes_due ON notes(due_date, due_time) WHERE due_date IS NOT NULL;
CREATE INDEX idx_notes_status ON notes(status);
