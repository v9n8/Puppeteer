-- Auto-pause of a schedule that keeps failing (CG-10): run state, not config, so not in backup.
ALTER TABLE schedules ADD COLUMN consecutive_failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE schedules ADD COLUMN paused_reason TEXT;
