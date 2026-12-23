// Typed wrappers for the note deadline reminder commands (src-tauri/src/commands/note_reminders.rs).
import { invoke } from '@/lib/tauri'
import type { ReminderSource } from '@/lib/noteReminders'

/** Emitted when a reminder notification is clicked; payload {@link NoteReminderClicked}. */
export const NOTE_REMINDER_CLICKED = 'note-reminder-clicked'

export interface NoteReminderClicked {
  kind: ReminderSource['kind']
  id: string
}

/**
 * The notes with a deadline that is not done: secret ones once the vault was unlocked since the
 * start, those with a public deadline reminder always (`secret_public`, by handle).
 */
export const noteRemindersList = () => invoke<ReminderSource[]>('note_reminders_list')

/**
 * Show the reminder of `s` and mark its deadline as reminded once the OS accepted it. `heading` is
 * the kind's fixed title, `deadline` the deadline label; the backend builds the body from the stored
 * note. Rejects with `stale` (nothing shown) when the note changed, is done or was already reminded
 * for that deadline, and with `notify_failed` (nothing marked) when the OS refused the notification.
 */
export const noteReminderFire = (s: ReminderSource, heading: string, deadline: string) =>
  invoke<void>('note_reminder_fire', { kind: s.kind, id: s.id, dueDate: s.due_date, dueTime: s.due_time, heading, deadline })

/**
 * Once per app start while the vault stays locked: say that secret note deadlines are waiting
 * (fixed text, no title, no count). Rejects with `stale` when there is nothing to say.
 */
export const noteReminderLockedFire = (heading: string, body: string) =>
  invoke<void>('note_reminder_locked_fire', { heading, body })
