// Pure helpers for the Calendar screen's "Calendars ▾" picker: which calendars are
// shown, given the saved choice (`calendar.shown_calendars`) and Google's own flags,
// and the next saved list after a tick. Free of Vue / `@/` imports so `node --test`
// can load it.
//
// The saved list is read the same way by the backend (`gcalendar::wanted_calendars`):
// - no valid list: every account shows Google's choice (selected or primary);
// - an account the list names (`"A|cal"`, or `"A|"` = none of its calendars): exactly those;
// - an account it does not name (e.g. connected later in Settings): Google's choice,
//   so a new account never comes up blank.
// Entries of other sources (`puppeteer|…`) survive every write, are never sent to
// Google and never counted as calendars.

export const SHOWN_CALENDARS_SETTING = 'calendar.shown_calendars'

/** Prefix of the app's own overlay ids in the saved list (not Google calendars). */
const APP_SOURCE_PREFIX = 'puppeteer|'

/** The fields of a Google calendar (store `CalendarMeta`) the picker reads. */
export interface PickerCalendar {
  account_id: string
  calendar_id: string
  selected: boolean
  primary: boolean
  access_role: string | null
}

export type AccountState = 'all' | 'some' | 'none'

export function calendarKey(accountId: string, calendarId: string): string {
  return `${accountId}|${calendarId}`
}

/** The saved list, or null (Google's choice everywhere) when absent or not a JSON array. */
export function parseShownCalendars(raw: string | null | undefined): string[] | null {
  if (!raw) return null
  let value: unknown
  try {
    value = JSON.parse(raw)
  } catch {
    return null // hand-edited or truncated: fall back to Google's choice
  }
  if (!Array.isArray(value)) return null
  return value.filter((e): e is string => typeof e === 'string')
}

/** Calendar ids the list names for `accountId`, or null when it names none of them. */
function namedCalendars(shown: string[] | null, accountId: string): string[] | null {
  if (!shown) return null
  const prefix = `${accountId}|`
  const named = shown.filter(e => e.startsWith(prefix)).map(e => e.slice(prefix.length))
  return named.length ? named : null
}

export function isCalendarShown(cal: PickerCalendar, shown: string[] | null): boolean {
  const named = namedCalendars(shown, cal.account_id)
  return named ? named.includes(cal.calendar_id) : cal.selected || cal.primary
}

/** N of "Calendars (N)": shown Google calendars; ids of removed calendars count nothing. */
export function shownCount(cals: readonly PickerCalendar[], shown: string[] | null): number {
  return cals.filter(c => isCalendarShown(c, shown)).length
}

/** The account row's tick: all / some (the dash) / none of its calendars shown. */
export function accountState(
  cals: readonly PickerCalendar[],
  shown: string[] | null,
  accountId: string,
): AccountState {
  const own = cals.filter(c => c.account_id === accountId)
  const on = own.filter(c => isCalendarShown(c, shown)).length
  if (on === 0) return 'none'
  return on === own.length ? 'all' : 'some'
}

/**
 * Next saved list with every calendar of `accountId` written out (`"A|"` when none
 * stays on). Other accounts' entries and other sources' ids are kept as they are;
 * ids of this account's removed calendars are dropped. Sorted and unique, so equal
 * choices store equal text.
 */
function withAccountWritten(
  cals: readonly PickerCalendar[],
  shown: string[] | null,
  accountId: string,
  isOn: (cal: PickerCalendar) => boolean,
): string[] {
  const prefix = `${accountId}|`
  const kept = (shown ?? []).filter(e => !e.startsWith(prefix))
  const own = cals
    .filter(c => c.account_id === accountId && isOn(c))
    .map(c => calendarKey(accountId, c.calendar_id))
  return [...new Set([...kept, ...(own.length ? own : [prefix])])].sort()
}

/** Tick / untick one calendar; the rest of its account keeps what it shows now (Google's choice included). */
export function withCalendar(
  cals: readonly PickerCalendar[],
  shown: string[] | null,
  cal: PickerCalendar,
  on: boolean,
): string[] {
  return withAccountWritten(cals, shown, cal.account_id, c =>
    c.calendar_id === cal.calendar_id ? on : isCalendarShown(c, shown),
  )
}

/** Tick / untick every calendar of one account. */
export function withAccount(
  cals: readonly PickerCalendar[],
  shown: string[] | null,
  accountId: string,
  on: boolean,
): string[] {
  return withAccountWritten(cals, shown, accountId, () => on)
}

/**
 * `events` without those of calendars the choice no longer shows, so an untick hides them at
 * once, and an offline reload (which keeps the events already on screen) cannot bring them
 * back. An event of a calendar not in `cals` (list not loaded yet) stays.
 */
export function eventsOfShownCalendars<E extends { account_id: string; calendar_id: string }>(
  events: E[],
  cals: readonly PickerCalendar[],
  shown: string[] | null,
): E[] {
  const byKey = new Map(cals.map(c => [calendarKey(c.account_id, c.calendar_id), c]))
  return events.filter(e => {
    const cal = byKey.get(calendarKey(e.account_id, e.calendar_id))
    return !cal || isCalendarShown(cal, shown)
  })
}

/** The `calendars` argument of `list_google_calendar_events`: the saved list without other sources' ids. */
export function calendarsForBackend(shown: string[] | null): string[] | null {
  return shown && shown.filter(e => !e.startsWith(APP_SOURCE_PREFIX))
}

/**
 * The saved text changed in a way Google sees: false when only other sources' ids moved
 * (ticking "From Puppeteer"), so the grid does not reload every calendar for nothing. An
 * absent list and one naming no account both mean Google's choice everywhere.
 */
export function googleChoiceChanged(before: string | null | undefined, now: string | null | undefined): boolean {
  const norm = (raw: string | null | undefined) =>
    JSON.stringify([...(calendarsForBackend(parseShownCalendars(raw)) ?? [])].sort())
  return norm(before) !== norm(now)
}

/** Google lets this account read the calendar but not change it. */
export function isReadOnlyCalendar(cal: Pick<PickerCalendar, 'access_role'>): boolean {
  return cal.access_role === 'reader' || cal.access_role === 'freeBusyReader'
}
