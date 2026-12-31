// The event editor's form logic (components/calendar/EventEditorModal.vue):
// moving the start keeps the length, whether the form changed since it opened,
// which "Add:" chips show, and the payload a save sends. An edit sends only
// what changed: unchanged times keep the event's own zone, an untouched
// description keeps its formatting, and Google's PATCH replaces arrays.
// Times are wall clocks (`YYYY-MM-DD`, `HH:mm`) in the zone picked in the form.
// Pure: `node --test` can load it.
import type {
  CalAttendee,
  CalReminders,
  EventDateTimePayload,
  EventPayload,
  EventReminderOverride,
  SendUpdates,
} from '@/stores/googleCalendar'
import { defaultSendUpdates, type WriteSnapshot } from './calendarRecurrence.ts'
import { guestAndReminderPatch } from './calendarEdit.ts'
import { buildRRule, recurrenceKey, type RecurrenceChoice } from './calendarRRule.ts'
import { stripHtml } from './calendarText.ts'

export interface TimeFields {
  allDay: boolean
  startDate: string
  startTime: string
  /** Inclusive: an all-day event's last day. */
  endDate: string
  endTime: string
}

export interface EditorSnapshot extends TimeFields {
  title: string
  /** `"<accountId>|<calendarId>"`. */
  calendar: string
  /** IANA zone the wall clocks are in. */
  timeZone: string
  recurrence: RecurrenceChoice
  guests: string[]
  /** Text typed in the guest field, not added yet. */
  guestDraft: string
  meet: boolean
  location: string
  description: string
  reminders: EventReminderOverride[]
}

const MINUTE = 60_000
const DAY = 24 * 60 * MINUTE
// Wall clocks read as UTC: a length never shifts across a DST change.
const wall = (date: string, time = '00:00'): number => Date.parse(`${date}T${time}:00Z`)
const fromWall = (ms: number) => {
  const iso = new Date(ms).toISOString()
  return { date: iso.slice(0, 10), time: iso.slice(11, 16) }
}

/** The day after a `YYYY-MM-DD` date. */
export function nextDay(date: string): string {
  return fromWall(wall(date) + DAY).date
}

/**
 * The fields after the start moved to `next`: the end moves along and the
 * length stays (wall-clock minutes, or whole days when all-day). An end that
 * was not after the start gives one hour (all-day: the same day).
 */
export function keepDuration(prev: TimeFields, next: Pick<TimeFields, 'startDate' | 'startTime'>): TimeFields {
  const out = { ...prev, ...next }
  if (prev.allDay) {
    const days = Math.max(0, (wall(prev.endDate) - wall(prev.startDate)) / DAY)
    const end = wall(next.startDate) + days * DAY
    return Number.isNaN(end) ? out : { ...out, endDate: fromWall(end).date }
  }
  let length = wall(prev.endDate, prev.endTime) - wall(prev.startDate, prev.startTime)
  if (!(length > 0)) length = 60 * MINUTE
  const end = wall(next.startDate, next.startTime) + length
  if (Number.isNaN(end)) return out
  const e = fromWall(end)
  return { ...out, endDate: e.date, endTime: e.time }
}

/**
 * The fields with a new end time. Same day and not after the start: it ends
 * the next day (an overnight event), so the end date shows and can move.
 * `rolled`: an earlier end time moved the end to the next day this way (the
 * date was not picked); an end time after the start then brings it back.
 */
export function withEndTime(prev: TimeFields, endTime: string, rolled = false): TimeFields {
  const out = { ...prev, endTime }
  if (prev.allDay) return out
  if (prev.endDate === prev.startDate && endTime <= prev.startTime) out.endDate = nextDay(prev.startDate)
  else if (rolled && prev.endDate === nextDay(prev.startDate) && endTime > prev.startTime) out.endDate = prev.startDate
  return out
}

/**
 * The fields after switching all-day on or off. On: the days the times
 * covered (an end at midnight does not count its day). Off: the kept times,
 * or one hour from the start when they no longer make a range.
 */
export function withAllDay(prev: TimeFields, allDay: boolean): TimeFields {
  if (prev.allDay === allDay) return prev
  const out = { ...prev, allDay }
  if (allDay) {
    if (prev.endTime === '00:00' && prev.endDate > prev.startDate) out.endDate = fromWall(wall(prev.endDate) - DAY).date
    if (out.endDate < out.startDate) out.endDate = out.startDate
    return out
  }
  if (!(wall(out.endDate, out.endTime) > wall(out.startDate, out.startTime))) {
    const e = fromWall(wall(out.startDate, out.startTime) + 60 * MINUTE)
    out.endDate = e.date
    out.endTime = e.time
  }
  return out
}

/** A timed start / end: the wall clock and the zone Google applies to it. */
export function timedDateTime(date: string, time: string, timeZone: string): { dateTime: string; timeZone: string } {
  return { dateTime: `${date}T${time}:00`, timeZone }
}

/** The `start` / `end` of the form; an all-day end goes out exclusive (the next day), as Google wants. */
export function eventTimes(f: TimeFields & { timeZone: string }): { start: EventDateTimePayload; end: EventDateTimePayload } {
  if (f.allDay) return { start: { date: f.startDate }, end: { date: nextDay(f.endDate) } }
  return { start: timedDateTime(f.startDate, f.startTime, f.timeZone), end: timedDateTime(f.endDate, f.endTime, f.timeZone) }
}

/** Whether the date, time, all-day flag or zone differ. */
export function timesChanged(a: TimeFields & { timeZone: string }, b: TimeFields & { timeZone: string }): boolean {
  if (a.allDay !== b.allDay || a.startDate !== b.startDate || a.endDate !== b.endDate) return true
  if (a.allDay) return false
  return a.startTime !== b.startTime || a.endTime !== b.endTime || a.timeZone !== b.timeZone
}

const emailKey = (email: string): string => email.trim().toLowerCase()
const reminderKey = (rows: EventReminderOverride[]): string[] => rows.map(r => `${r.method}:${r.minutes}`).sort()

/** A copy of the form, detached from Vue's reactivity. */
export function cloneSnapshot(s: EditorSnapshot): EditorSnapshot {
  return JSON.parse(JSON.stringify(s)) as EditorSnapshot
}

/**
 * Whether the form differs from what it showed when it opened: guests are a
 * set (case and order ignored), reminders too; times hidden by all-day and
 * choices a repeat preset does not use do not count.
 */
export function isDirty(baseline: EditorSnapshot, current: EditorSnapshot): boolean {
  const key = (s: EditorSnapshot) =>
    JSON.stringify([
      s.title,
      s.calendar,
      s.allDay,
      s.startDate,
      s.endDate,
      s.allDay ? '' : `${s.startTime} ${s.endTime} ${s.timeZone}`,
      recurrenceKey(s.recurrence),
      [...new Set(s.guests.map(emailKey))].sort(),
      s.guestDraft.trim(),
      s.meet,
      s.location,
      s.description,
      reminderKey(s.reminders),
    ])
  return key(baseline) !== key(current)
}

export const EMAIL_RE = /^[^\s@]+@[^\s@]+\.[^\s@]+$/

/** Whether `email` was not on the event's guest list when the editor opened (case ignored). */
export function isNewGuest(initial: CalAttendee[], email: string): boolean {
  return !initial.some(a => emailKey(a.email) === emailKey(email))
}

/** The guest list with `draft` added: trimmed, once (case ignored); 'invalid' when it is not an email. */
export function addGuest(list: string[], draft: string): string[] | 'invalid' {
  const email = draft.trim()
  if (!email) return list
  if (!EMAIL_RE.test(email)) return 'invalid'
  return list.some(e => emailKey(e) === emailKey(email)) ? list : [...list, email]
}

/** A guest added in this editor whose email is not valid; guests Google already had are not checked. */
export function badNewGuest(initial: CalAttendee[], guests: string[]): string | null {
  return guests.find(e => isNewGuest(initial, e) && !EMAIL_RE.test(e.trim())) ?? null
}

// Real tags (`<b>`, `<br/>`, `</p>`), not a "<" in plain text such as "a < b".
const HTML_TAG = /<\/?[a-z][a-z0-9]*(\s[^<>]*)?\/?>/i

/** The description as the editor shows it: plain text, and whether formatting was dropped. */
export function descriptionPrefill(raw: string): { text: string; hadHtml: boolean } {
  return HTML_TAG.test(raw) ? { text: stripHtml(raw), hadHtml: true } : { text: raw, hadHtml: false }
}

export type EditorField = 'guests' | 'meet' | 'recurrence' | 'location' | 'description' | 'reminders'

/** The "Add:" chips, in the drawing's order. */
export const CHIP_ORDER: readonly EditorField[] = ['guests', 'meet', 'recurrence', 'location', 'description', 'reminders']

/** Whether a field has a value, so its row shows without its chip. */
export function fieldHasValue(f: EditorSnapshot, field: EditorField): boolean {
  switch (field) {
    case 'guests':
      return f.guests.length > 0
    case 'meet':
      return f.meet
    case 'recurrence':
      return f.recurrence.preset !== 'none'
    case 'location':
      return f.location !== ''
    case 'description':
      return f.description !== ''
    case 'reminders':
      return f.reminders.length > 0
  }
}

/**
 * The chips of the "Add:" row: fields with no value and no row opened. An
 * occurrence of a recurring event has no repeat chip: Google refuses a rule on
 * it, and its series' rule is not loaded.
 */
export function addChips(f: EditorSnapshot, opened: ReadonlySet<EditorField>, instance: boolean): EditorField[] {
  return CHIP_ORDER.filter(field => !fieldHasValue(f, field) && !opened.has(field) && !(instance && field === 'recurrence'))
}

export interface PayloadInput {
  mode: 'create' | 'edit'
  /** The form as it opened. */
  baseline: EditorSnapshot
  form: EditorSnapshot
  /** Guests and reminders as Google had them. */
  initial: { attendees: CalAttendee[]; reminders: CalReminders | null }
  /** An occurrence of a recurring event. */
  instance: boolean
  meetRequestId: string
}

/** What a save sends: everything set when creating, only what changed when editing. */
export function buildEventPayload(i: PayloadInput): EventPayload {
  const { form, baseline } = i
  const create = i.mode === 'create'
  const p: EventPayload = { summary: form.title }
  if (create || timesChanged(baseline, form)) Object.assign(p, eventTimes(form))
  if (create ? form.location.trim() !== '' : form.location !== baseline.location) p.location = form.location
  if (create ? form.description.trim() !== '' : form.description !== baseline.description) p.description = form.description
  Object.assign(p, guestAndReminderPatch(i.initial, form.guests, form.reminders))
  if (!i.instance) {
    const rule = buildRRule(form.recurrence, form.startDate, form.allDay, form.timeZone)
    const had = create ? null : buildRRule(baseline.recurrence, baseline.startDate, baseline.allDay, baseline.timeZone)
    if (rule && rule !== had) p.recurrence = [rule]
  }
  if (form.meet && !baseline.meet) {
    p.conferenceData = { createRequest: { requestId: i.meetRequestId, conferenceSolutionKey: { type: 'hangoutsMeet' } } }
  }
  return p
}

/** The part of a payload that decides whether guests are mailed (`defaultSendUpdates`). */
export function writeSnapshot(
  p: EventPayload,
  people: Pick<WriteSnapshot, 'guests' | 'attendees'>,
  meet: boolean,
): WriteSnapshot {
  return { start: p.start, end: p.end, location: p.location, recurrence: p.recurrence, ...people, meet }
}

/** The "Email guests" box as `sendUpdates`: hidden (nobody to mail) or off → nobody is mailed. */
export function sendUpdatesFor(guestCount: number, checked: boolean): SendUpdates {
  return guestCount > 0 && checked ? 'all' : 'none'
}

/**
 * Who a save mails. The user's click on the box wins; untouched, the default
 * rule judges the payload actually sent, so an "all events" save that drops a
 * date-only change mails nobody.
 */
export function saveSendUpdates(
  /** The box as the user set it; null while they have not clicked it. */
  choice: boolean | null,
  before: WriteSnapshot | null,
  sent: EventPayload,
  people: Pick<WriteSnapshot, 'guests' | 'attendees'>,
  meet: boolean,
): SendUpdates {
  if (choice !== null) return sendUpdatesFor(people.guests.length, choice)
  return defaultSendUpdates(before, writeSnapshot(sent, people, meet))
}
