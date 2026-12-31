-- What the loop does with a slot that came due while the app was closed or the machine slept
-- (`schedules::catch_up`): 'within_2h' (default) runs it when at most 2 hours late, else records it
-- as missed; 'always' runs it once however late; 'skip' records it as missed. Old rows get the default.
-- ADD COLUMN only: rebuilding `schedules` would cascade-delete every `schedule_firings` row.
ALTER TABLE schedules ADD COLUMN catch_up TEXT NOT NULL DEFAULT 'within_2h';
