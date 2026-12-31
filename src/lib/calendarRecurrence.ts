// What an event write asks and sends beyond its fields: whether Google mails the
// guests (`sendUpdates`), the "this event / all events" dialog of a recurring
// event, and the payload of an "all events" edit.
// Only `import type` from the store: node --test loads this file as is.
import { parseDateTime, toCalendarDateTime, toTimeZone, toZoned } from '@internationalized/date'
import type {
  CalEvent,
  EventDateTimePayload,
  EventPayload,
  SendUpdates,
  WriteOptions,
  WriteScope,
} from '@/stores/googleCalendar'

/**
 * The part of an event that decides whether guests are mailed. A field left
 * undefined in the `after` snapshot was not sent, so it did not change.
 */
export interface WriteSnapshot {
  start?: EventDateTimePayload
  end?: EventDateTimePayload
  location?: string
  recurrence?: string[]
  /** Lower-cased emails of everyone but me and rooms: who can be mailed. */
  guests: string[]
  /** Lower-cased emails of everyone but me, rooms included: a room removed is a change of place. */
  attendees: string[]
  /** Has, or asks for, a Google Meet. */
  meet: boolean
}

/** What the user picked in the scope / delete dialog. */
export interface ScopeChoice {
  scope: WriteScope
  notify: boolean
}

export interface ScopeDialogModel {
  recurring: boolean
  /** People other than me; a room is not mailed, so it does not count. */
  guestCount: number
  notifyDefault: boolean
}

const emailKey = (email: string): string => email.trim().toLowerCase()

/** The guests among `emails`: trimmed, lower-cased, without `notGuests` and duplicates. */
export function guestEmails(emails: string[], notGuests: string[]): string[] {
  const skip = new Set(notGuests.map(emailKey))
  const out: string[] = []
  for (const email of emails) {
    const key = emailKey(email)
    if (key && !skip.has(key) && !out.includes(key)) out.push(key)
  }
  return out
}

/** Emails on the guest list that are me: the account, and the calendar Google marks `self`. */
export function selfEmails(ev: CalEvent | null, accountEmail: string | null): string[] {
  const out = accountEmail ? [accountEmail] : []
  for (const a of ev?.attendees ?? []) if (a.is_self) out.push(a.email)
  return out
}

/** Emails on the guest list that are not guests: me, and rooms. */
export function notGuestEmails(ev: CalEvent | null, accountEmail: string | null): string[] {
  return [...selfEmails(ev, accountEmail), ...(ev?.attendees ?? []).filter(a => a.resource).map(a => a.email)]
}

const sameTime = (a: EventDateTimePayload | undefined, b: EventDateTimePayload | undefined): boolean =>
  (a?.date ?? '') === (b?.date ?? '') &&
  (a?.dateTime ?? '') === (b?.dateTime ?? '') &&
  (a?.timeZone ?? '') === (b?.timeZone ?? '')

const sameSet = (a: string[], b: string[]): boolean => a.length === b.length && a.every(x => b.includes(x))

/**
 * Whether Google should mail the guests about a create (`before` null) or an edit.
 * Nobody to mail → 'none'. An edit mails only for what changes a guest's plans:
 * time, recurrence, place, the guest list or a new Meet link; not a title,
 * description or reminder change.
 */
export function defaultSendUpdates(before: WriteSnapshot | null, after: WriteSnapshot): SendUpdates {
  if (!after.guests.length) return 'none'
  if (!before) return 'all'
  const changed =
    (after.start !== undefined && !sameTime(before.start, after.start)) ||
    (after.end !== undefined && !sameTime(before.end, after.end)) ||
    (after.location !== undefined && after.location.trim() !== (before.location ?? '').trim()) ||
    (after.recurrence !== undefined && after.recurrence.join('\n') !== (before.recurrence ?? []).join('\n')) ||
    !sameSet(before.attendees, after.attendees) ||
    (!before.meet && after.meet)
  return changed ? 'all' : 'none'
}

/** What the scope / delete dialog shows for an event; guests counted as the editor counts them. */
export function scopeDialogModel(ev: CalEvent | null, accountEmail: string | null): ScopeDialogModel {
  const guestCount = guestEmails((ev?.attendees ?? []).map(a => a.email), notGuestEmails(ev, accountEmail)).length
  return { recurring: !!ev?.recurring_event_id, guestCount, notifyDefault: guestCount > 0 }
}

/** The options of a delete: guests are mailed only when there are some and the box is on. */
export function deleteOptions(model: ScopeDialogModel, choice: ScopeChoice): WriteOptions {
  return {
    sendUpdates: model.guestCount > 0 && choice.notify ? 'all' : 'none',
    scope: model.recurring ? choice.scope : 'instance',
  }
}

const MINUTE = 60_000
const DAY = 24 * 60 * MINUTE
// Wall-clock strings read as UTC, so a length never shifts across a DST change.
const wallMs = (v: string): number => Date.parse(`${v.length === 10 ? `${v}T00:00:00` : v}Z`)

/** Time of day, length, all-day flag and zone of a start / end; the date is left out. */
function timeShape(start: EventDateTimePayload | undefined, end: EventDateTimePayload | undefined): string | null {
  if (start?.date && end?.date) return `all-day ${(wallMs(end.date) - wallMs(start.date)) / DAY}`
  if (start?.dateTime && end?.dateTime) {
    const length = (wallMs(end.dateTime) - wallMs(start.dateTime)) / MINUTE
    return `${start.dateTime.slice(11, 16)} ${length} ${start.timeZone ?? ''}`
  }
  return null
}

/**
 * Whether an "all events" edit changes the series' time. A new date alone does
 * not count: the series keeps its own days (changing them is done on Google).
 */
export function seriesTimeChanged(before: WriteSnapshot, payload: EventPayload): boolean {
  if (!payload.start || !payload.end) return false
  return timeShape(before.start, before.end) !== timeShape(payload.start, payload.end)
}

const startDay = (p: EventDateTimePayload | undefined): string => p?.date ?? p?.dateTime?.slice(0, 10) ?? ''

/** Whether an edit moves the occurrence to another day; "all events" cannot carry that (the series keeps its days). */
export function seriesDateChanged(before: WriteSnapshot, payload: EventPayload): boolean {
  if (!payload.start) return false
  return startDay(before.start) !== startDay(payload.start)
}

function inZone(p: EventDateTimePayload, zone: string): EventDateTimePayload {
  if (!p.dateTime || !p.timeZone || p.timeZone === zone) return p
  // 'compatible': a wall clock in a DST gap moves later, in an overlap takes the earlier one.
  const zoned = toTimeZone(toZoned(parseDateTime(p.dateTime), p.timeZone, 'compatible'), zone)
  return { dateTime: toCalendarDateTime(zoned).toString(), timeZone: zone }
}

/**
 * The payload of an "all events" edit. Unchanged times are dropped, so an
 * occurrence moved alone earlier cannot drag the series to its time. Changed
 * timed values are re-expressed in the event's own zone: the backend moves them
 * onto the series' first day without converting zones.
 */
export function seriesPayload(before: WriteSnapshot, payload: EventPayload, eventZone: string | null): EventPayload {
  const out: EventPayload = { ...payload }
  if (!seriesTimeChanged(before, payload)) {
    delete out.start
    delete out.end
    return out
  }
  if (eventZone && out.start?.dateTime && out.end?.dateTime) {
    out.start = inZone(out.start, eventZone)
    out.end = inZone(out.end, eventZone)
  }
  return out
}

/** The occurrence's day in the dialog: "30/12" in Vietnamese, "Dec 30" in English. */
export function occurrenceLabel(start: Date, locale: string): string {
  if (locale.startsWith('vi')) {
    // Intl's vi-VN day/month reads "30-12"; the drawing writes "30/12".
    return `${String(start.getDate()).padStart(2, '0')}/${String(start.getMonth() + 1).padStart(2, '0')}`
  }
  return new Intl.DateTimeFormat('en-US', { month: 'short', day: 'numeric' }).format(start)
}
