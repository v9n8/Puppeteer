// Typed wrappers for the note deadline reminder commands (src-tauri/src/commands/note_reminders.rs).
// Local only: a remote desktop is refused both.
import { invoke } from '@/lib/tauri'
import type { ReminderSource } from '@/lib/noteReminders'

/** Emitted when a reminder notification is clicked; payload {@link NoteReminderClicked}. */
export const NOTE_REMINDER_CLICKED = 'note-reminder-clicked'

export interface NoteReminderClicked {
  kind: ReminderSource['kind']
  id: string
}

/** The notes with a deadline that is not done (secret ones only once the vault was unlocked). */
export const noteRemindersList = () => invoke<ReminderSource[]>('note_reminders_list')

/**
 * Show the reminder of `s` and mark its deadline as reminded. Rejects with `stale` (nothing
 * shown) when the note changed, is done or was already reminded for that deadline.
 */
export const noteReminderFire = (s: ReminderSource, title: string, body: string) =>
  invoke<void>('note_reminder_fire', { kind: s.kind, id: s.id, dueDate: s.due_date, dueTime: s.due_time, title, body })
