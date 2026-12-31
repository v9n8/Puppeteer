// Typed wrappers for the meeting note commands of the Calendar (src-tauri/src/commands/gcalendar_notes.rs).
import { invoke } from '@/lib/tauri'

/** The live note linked to one event occurrence. */
export interface LinkedNote {
  note_id: string
  title: string
}

/** `created`: this call made the note (the caller broadcasts it). */
export interface EnsuredNote extends LinkedNote {
  created: boolean
}

/** The live notes of the given occurrences of one calendar, by event id; an event without one is absent. */
export const calendarEventNotes = (accountId: string, calendarId: string, eventIds: string[]) =>
  invoke<Record<string, LinkedNote>>('calendar_event_note_get', { accountId, calendarId, eventIds })

/** The occurrence's live note, made from `title` / `content` when it has none. */
export const ensureCalendarEventNote = (
  accountId: string,
  calendarId: string,
  eventId: string,
  title: string,
  content: string,
) => invoke<EnsuredNote>('calendar_event_note_ensure', { accountId, calendarId, eventId, title, content })
