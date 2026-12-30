-- Side chats were named "<main title> (side chat)" by the app when created (no UI could rename
-- one before), so every title a side chat row holds is app-made. Clear them: a side chat is now
-- unnamed until the user names it, and its tab titles it from its first prompt. Kept side chats
-- (side_of_run_id NULL) are sessions and keep their title. Data only; the pre-migration copy
-- (db_snapshot) is the way back.
UPDATE runs SET title = NULL WHERE side_of_run_id IS NOT NULL;
