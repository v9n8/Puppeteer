// Meeting notes of a Calendar event: the note template and the composer text of
// the session opened from it. Pure: no Vue, Tauri or `@/` imports, so `node --test`
// can load it; labels come in from i18n.
import { parseEventTime } from './calendar.ts'
import { stripHtml } from './calendarText.ts'
import { formatDate } from './dateFormat.ts'

export interface MeetingAttendee {
  email: string
  display_name: string | null
  resource?: boolean
}

/** Guest names in Google's order: display name, else email; rooms (resource) left out. */
export function meetingGuests(attendees: readonly MeetingAttendee[]): string[] {
  return attendees.filter((a) => !a.resource).map((a) => a.display_name?.trim() || a.email)
}

/** The occurrence's local date in the app's one date format; an all-day start is read as a local date. */
export function meetingDateText(ev: { start: string; end: string; all_day: boolean }): string {
  return formatDate(parseEventTime(ev).start)
}

export interface MeetingNoteInput {
  title: string
  dateText: string
  whenText: string
  guests: string[]
  meetLink: string | null
  description: string | null
}

export interface MeetingNoteLabels {
  noTitle: string
  time: string
  guests: string
  meet: string
}

/**
 * The note template: title "<event title or noTitle> · <date>"; content lines
 * "Time: …", "Guests: a, b", "Google Meet: <url>", a blank line, then the
 * description as plain text — each only when it has a value.
 */
export function meetingNoteDraft(
  input: MeetingNoteInput,
  labels: MeetingNoteLabels,
): { title: string; content: string } {
  const title = `${input.title.trim() || labels.noTitle} · ${input.dateText}`
  const lines: string[] = []
  if (input.whenText.trim()) lines.push(`${labels.time}: ${input.whenText.trim()}`)
  if (input.guests.length) lines.push(`${labels.guests}: ${input.guests.join(', ')}`)
  if (input.meetLink?.trim()) lines.push(`${labels.meet}: ${input.meetLink.trim()}`)
  const description = input.description ? stripHtml(input.description) : ''
  if (description) {
    if (lines.length) lines.push('')
    lines.push(description)
  }
  return { title, content: lines.join('\n') }
}

/** The composer text: the note reference, the context line, and the preparation request only when asked. */
export function meetingSessionText(p: {
  reference: string
  context: string
  prepare: boolean
  prepareRequest: string
}): string {
  const lines = [p.reference, p.context]
  if (p.prepare) lines.push(p.prepareRequest)
  return lines.join('\n')
}
