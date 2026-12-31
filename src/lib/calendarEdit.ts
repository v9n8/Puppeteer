// What an event edit sends to Google for guests and reminders. Google's PATCH
// replaces arrays, so each list goes out only when the user changed it, and
// then whole: a kept guest keeps its own fields (response, name, optional…),
// or saving a new title would reset everyone's answer.
// Only `import type`: node --test loads this file as is.
import type {
  CalAttendee,
  CalReminders,
  EventAttendee,
  EventPayload,
  EventReminderOverride,
  EventReminders,
} from '@/stores/googleCalendar'

const emailKey = (email: string): string => email.trim().toLowerCase()

/** The editor's guest rows for an event. */
export function attendeeEmails(list: CalAttendee[]): string[] {
  return list.map(a => a.email)
}

/** The editor's reminder rows: none when the event uses the calendar's default reminders. */
export function reminderRows(r: CalReminders | null): EventReminderOverride[] {
  if (!r || r.use_default) return []
  return r.overrides.map(o => ({ ...o }))
}

function keptAttendee(a: CalAttendee): EventAttendee {
  const out: EventAttendee = { email: a.email, responseStatus: a.response_status }
  if (a.display_name) out.displayName = a.display_name
  if (a.organizer) out.organizer = true
  if (a.optional) out.optional = true
  if (a.resource) out.resource = true
  if (a.comment) out.comment = a.comment
  if (a.additional_guests > 0) out.additionalGuests = a.additional_guests
  return out
}

/**
 * The `attendees` to send, or undefined when the guest list is unchanged
 * (emails compared trimmed and case-insensitively, order ignored).
 */
export function attendeesPatch(initial: CalAttendee[], emails: string[]): EventAttendee[] | undefined {
  const byKey = new Map(initial.map(a => [emailKey(a.email), a]))
  const out: EventAttendee[] = []
  const seen = new Set<string>()
  for (const email of emails) {
    const key = emailKey(email)
    if (!key || seen.has(key)) continue
    seen.add(key)
    const kept = byKey.get(key)
    out.push(kept ? keptAttendee(kept) : { email: email.trim() })
  }
  const unchanged = seen.size === byKey.size && [...seen].every(k => byKey.has(k))
  return unchanged ? undefined : out
}

const reminderKeys = (rows: EventReminderOverride[]): string =>
  rows.map(r => `${r.method}:${r.minutes}`).sort().join(',')

/**
 * The `reminders` to send, or undefined when the rows are unchanged (order
 * ignored). No rows means the calendar's default reminders, as when creating.
 */
export function remindersPatch(initial: CalReminders | null, rows: EventReminderOverride[]): EventReminders | undefined {
  if (reminderKeys(rows) === reminderKeys(reminderRows(initial))) return undefined
  if (!rows.length) return { useDefault: true, overrides: [] }
  return { useDefault: false, overrides: rows.map(r => ({ ...r })) }
}

/** The guest and reminder part of an event payload: only the keys that changed. */
export function guestAndReminderPatch(
  initial: { attendees: CalAttendee[]; reminders: CalReminders | null },
  emails: string[],
  rows: EventReminderOverride[],
): Pick<EventPayload, 'attendees' | 'reminders'> {
  const out: Pick<EventPayload, 'attendees' | 'reminders'> = {}
  const attendees = attendeesPatch(initial.attendees, emails)
  if (attendees) out.attendees = attendees
  const reminders = remindersPatch(initial.reminders, rows)
  if (reminders) out.reminders = reminders
  return out
}
