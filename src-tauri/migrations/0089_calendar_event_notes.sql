-- Meeting notes of the Calendar: the note of one event occurrence (the instance id of a recurring
-- event, so each meeting of a series has its own). Not backed up: event ids belong to a Google
-- account; the notes themselves are. Deleting a note (purge, Make secret) drops its link; a note
-- in the Trash keeps it, and the app reads it as absent.
CREATE TABLE calendar_event_notes (
    account_id  TEXT NOT NULL,
    calendar_id TEXT NOT NULL,
    event_id    TEXT NOT NULL,
    note_id     TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    created_at  TEXT NOT NULL,
    PRIMARY KEY (account_id, calendar_id, event_id)
);
CREATE INDEX idx_calendar_event_notes_note ON calendar_event_notes(note_id);
