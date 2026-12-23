-- The "Note deadline reminders" switch (`feature.productivity.note_reminders`) is retired: Off is
-- now a value of the reminder lead, chosen from the Notes header. A user who had switched reminders
-- off keeps them off: the lead becomes `off`, whatever lead was saved. The old row goes in every
-- case. A switch reads as off only when its trimmed value is `false` (features::value_on).
INSERT OR REPLACE INTO settings (key, value)
SELECT 'notes.reminder_lead_minutes', 'off' FROM settings
 WHERE key = 'feature.productivity.note_reminders'
   AND TRIM(value, ' ' || char(9) || char(10) || char(13)) = 'false';

DELETE FROM settings WHERE key = 'feature.productivity.note_reminders';
