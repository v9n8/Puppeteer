-- TU-02: which side of a diff a kind 'file' quote was taken from. 'old' = the removed lines,
-- numbered in the old file (shown as "(before)"); NULL = the new / current file, and every
-- other kind. Kept so a sent card still reads "(before)" and rebuilds the prompt prefix.
ALTER TABLE run_quotes ADD COLUMN side TEXT;
