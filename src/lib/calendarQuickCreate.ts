// Quick create (components/calendar/QuickCreatePopover.vue): the calendar it writes to,
// its one-hour range and the payload it sends. Also the event editor's default calendar
// when it opens from quick create.
// Pure: no Vue, Tauri or `@/` imports, so `node --test` can load it.
import { fmtLocal } from './calendar.ts'

/** The fields of a writable calendar (store `CalendarMeta`) the default needs. */
export interface QuickCreateCalendar {
  account_id: string
  calendar_id: string
  primary: boolean
}

/** Settings key of the calendar the user last created an event in (`"<accountId>|<calendarId>"`). */
export const LAST_CALENDAR_SETTING = 'calendar.last_calendar'

const keyOf = (c: QuickCreateCalendar) => `${c.account_id}|${c.calendar_id}`

/**
 * `"<accountId>|<calendarId>"` to write to, or '' when nothing is writable: the last used
 * calendar while it is still writable, else the first writable account's primary (accounts
 * in the header's order), else its first writable calendar — the editor's own default.
 */
export function quickCreateDefaultCalendar(
  writable: readonly QuickCreateCalendar[],
  last: string | null | undefined,
  accounts: readonly { id: string }[],
): string {
  if (last && writable.some(c => keyOf(c) === last)) return last
  const account = accounts.find(a => writable.some(c => c.account_id === a.id))
  const cals = account ? writable.filter(c => c.account_id === account.id) : writable
  const pick = cals.find(c => c.primary) ?? cals[0]
  return pick ? keyOf(pick) : ''
}

/** Split a calendar key; null when it is not `"<account>|<calendar>"`. */
export function splitCalendarKey(key: string): { accountId: string; calendarId: string } | null {
  const bar = key.indexOf('|')
  if (bar <= 0 || bar === key.length - 1) return null
  return { accountId: key.slice(0, bar), calendarId: key.slice(bar + 1) }
}

/**
 * One wall-clock hour from `start` (a slot at 23:00 ends at 00:00 the next day). Set on the
 * clock, not +3600 s, so the night the clocks go back does not give "02:00 – 02:00".
 */
export function quickCreateRange(start: Date): { start: Date; end: Date } {
  const end = new Date(start)
  end.setHours(start.getHours() + 1)
  return { start, end }
}

const two = (n: number) => String(n).padStart(2, '0')

/** Local wall clock `YYYY-MM-DDTHH:mm:00`, sent with the time zone (as the editor does). */
function wallClock(d: Date): string {
  return `${fmtLocal(d)}T${two(d.getHours())}:${two(d.getMinutes())}:00`
}

/** The create payload: a title (may be empty, as in the editor) and a timed range in `timeZone`. */
export function quickCreatePayload(
  title: string,
  range: { start: Date; end: Date },
  timeZone: string,
): { summary: string; start: { dateTime: string; timeZone: string }; end: { dateTime: string; timeZone: string } } {
  return {
    summary: title.trim(),
    start: { dateTime: wallClock(range.start), timeZone },
    end: { dateTime: wallClock(range.end), timeZone },
  }
}
