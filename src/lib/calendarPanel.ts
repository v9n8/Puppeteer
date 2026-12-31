// The right panel of the Calendar screen: "Today" while no event is picked, the event's
// detail once one is (components/calendar/TodayPanel.vue, EventPanel.vue), closable and
// remembered per window. A narrow window has no panel: its list opens a drawer instead.
// Pure: no Vue, Tauri or `@/` imports, so `node --test` can load it.
import { addDays, parseEventTime, startOfDay } from './calendar.ts'
import { agendaGroups, isPast } from './calendarAgenda.ts'
import { isOngoing } from './calendarNow.ts'
import { isDeclined } from './calendarRsvp.ts'
import { keepStaleOnNetworkError } from './calendarSync.ts'
import { hhmm } from './calendarViews.ts'

/** localStorage key of the panel's open state; a per-window convenience, not an app setting. */
export const PANEL_OPEN_KEY = 'puppeteer.calendar.panelOpen'

/** Open unless it was closed ('0'); unreadable storage (none, refusing) keeps it open. */
export function readPanelOpen(storage: { getItem(key: string): string | null } | null): boolean {
  if (!storage) return true
  try {
    return storage.getItem(PANEL_OPEN_KEY) !== '0'
  } catch {
    return true
  }
}

/** False when there is no storage or it refused the write (private mode, quota): the caller logs it. */
export function writePanelOpen(storage: { setItem(key: string, value: string): void } | null, open: boolean): boolean {
  if (!storage) return false
  try {
    storage.setItem(PANEL_OPEN_KEY, open ? '1' : '0')
    return true
  } catch {
    return false
  }
}

/**
 * What the screen shows beside the grid: the docked panel on Today or on the picked event,
 * nothing while it is closed; a narrow window shows its list, and the drawer once a row is picked.
 */
export type PanelView = 'today' | 'event' | 'hidden' | 'list' | 'drawer'

export function panelView(hasSelection: boolean, narrow: boolean, panelOpen: boolean): PanelView {
  if (narrow) return hasSelection ? 'drawer' : 'list'
  if (!panelOpen) return 'hidden'
  return hasSelection ? 'event' : 'today'
}

/**
 * Esc goes back from the docked detail to Today, unless a dialog is open over the screen.
 * The narrow drawer closes on its own Esc; popovers and menus stop theirs before it gets here.
 */
export function escapeGoesBack(s: { hasSelection: boolean; narrow: boolean; modalOpen: boolean }): boolean {
  return s.hasSelection && !s.narrow && !s.modalOpen
}

interface KeyedEvent { account_id: string; calendar_id: string; id: string }

/** One occurrence across accounts: the same event id can sit in two calendars. */
export function eventKey(ev: KeyedEvent): string {
  return `${ev.account_id}|${ev.calendar_id}|${ev.id}`
}

/** The picked event after a reload: its fresh copy (a new answer, an edit), or the old copy when it left the list. */
export function reselect<E extends KeyedEvent>(selected: E | null, events: readonly E[]): E | null {
  if (!selected) return null
  const key = eventKey(selected)
  return events.find(ev => eventKey(ev) === key) ?? selected
}

/** A Meet link worth a button. */
export function hasMeet(ev: { meet_link: string | null }): boolean {
  return !!ev.meet_link?.trim()
}

export type PanelMenuItem = 'delete' | 'openInGoogle' | 'copyLink'

/** The footer's ⋯ rows, in the drawn order; empty → no ⋯ button. */
export function panelMenuItems(ev: { html_link: string | null }, canEdit: boolean): PanelMenuItem[] {
  const items: PanelMenuItem[] = []
  if (canEdit) items.push('delete')
  if (ev.html_link) items.push('openInGoogle', 'copyLink')
  return items
}

// ── Guests ──────────────────────────────────────────────────────────────────

export type GuestStatus = 'accepted' | 'tentative' | 'needsAction' | 'declined'

interface GuestLike {
  email: string
  display_name: string | null
  response_status: string
  organizer: boolean
  is_self: boolean
  resource: boolean
}

const STATUSES: readonly GuestStatus[] = ['accepted', 'tentative', 'needsAction', 'declined']

/** Google's answer, anything unknown read as "not answered". */
function statusOf(a: GuestLike): GuestStatus {
  return (STATUSES as readonly string[]).includes(a.response_status) ? a.response_status as GuestStatus : 'needsAction'
}

export interface GuestCounts {
  total: number
  accepted: number
  tentative: number
  needsAction: number
  declined: number
}

/** People on the guest list (rooms are not guests), me included, counted by answer. */
export function guestSummary(attendees: readonly GuestLike[]): GuestCounts {
  const c: GuestCounts = { total: 0, accepted: 0, tentative: 0, needsAction: 0, declined: 0 }
  for (const a of attendees) {
    if (a.resource) continue
    c.total++
    c[statusOf(a)]++
  }
  return c
}

/** The line shows only when someone besides me is invited: alone with a room is no guest list. */
export function hasGuests(attendees: readonly GuestLike[]): boolean {
  return attendees.some(a => !a.resource && !a.is_self)
}

/** The answers worth naming in "Guests (5) · 3 yes, 1 not answered, 1 no": count > 0, in that order. */
export function guestParts(c: GuestCounts): { status: GuestStatus; n: number }[] {
  return STATUSES.filter(s => c[s] > 0).map(s => ({ status: s, n: c[s] }))
}

export interface GuestRow {
  email: string
  /** Display name, else the email; the component says "You" for me. */
  name: string
  isSelf: boolean
  organizer: boolean
  status: GuestStatus
}

/** The opened list, in Google's order, rooms left out. */
export function guestRows(attendees: readonly GuestLike[]): GuestRow[] {
  return attendees
    .filter(a => !a.resource)
    .map(a => ({
      email: a.email,
      name: a.display_name?.trim() || a.email,
      isSelf: a.is_self,
      organizer: a.organizer,
      status: statusOf(a),
    }))
}

// ── Today ───────────────────────────────────────────────────────────────────

interface TimedEvent {
  title: string
  start: string
  end: string
  all_day: boolean
  self_response: string | null
}

/**
 * The "Next" card: the earliest timed event still to start today (machine-local day),
 * not one I declined; same start → by title. Minutes rounded up, so it never says "in 0 min".
 */
export function nextUp<E extends TimedEvent>(events: readonly E[], now: Date): { event: E; start: Date; end: Date; minutes: number } | null {
  const dayEnd = addDays(startOfDay(now), 1).getTime()
  let best: { event: E; start: Date; end: Date } | null = null
  for (const ev of events) {
    if (ev.all_day || isDeclined(ev)) continue
    const { start, end } = parseEventTime(ev)
    const t = start.getTime()
    if (t <= now.getTime() || t >= dayEnd) continue
    if (!best || t < best.start.getTime() || (t === best.start.getTime() && ev.title.localeCompare(best.event.title) < 0)) {
      best = { event: ev, start, end }
    }
  }
  if (!best) return null
  return { ...best, minutes: Math.ceil((best.start.getTime() - now.getTime()) / 60000) }
}

export interface TodayRow<E> {
  event: E
  allDay: boolean
  start: Date
  end: Date
  /** Ended (dimmed). */
  past: boolean
  /** Happening now (shaded). */
  ongoing: boolean
}

/** Today's events as the list shows them: all-day first, then by start; one crossing midnight is today's too. */
export function todayRows<E extends TimedEvent>(events: readonly E[], now: Date): TodayRow<E>[] {
  const day = startOfDay(now)
  const [group] = agendaGroups([...events], { start: day, end: addDays(day, 1) }, now)
  return (group?.rows ?? []).map(r => ({
    event: r.ev,
    allDay: r.allDay,
    start: r.start,
    end: r.end,
    past: isPast(r.ev, now),
    ongoing: isOngoing(r.ev, now),
  }))
}

/** Is local `now`'s day inside [bounds.start, bounds.end)? Then the grid's events already hold today. */
export function todayInBounds(now: Date, bounds: { start: Date; end: Date }): boolean {
  const day = startOfDay(now).getTime()
  return day >= bounds.start.getTime() && day < bounds.end.getTime()
}

type AccountErr = { account_id: string; code: string }

/** The Today list's own load: what it shows, and what the next answer is merged with. */
export interface TodayList<E> {
  events: E[]
  errors: AccountErr[]
  /** Time of the data shown (the kept data's while an account is offline). */
  ts: number
}

/**
 * Fold an answer for today into the list. The command answers a failed account with an
 * error row instead of throwing, so an account that went offline keeps its last events,
 * as the grid does (keepStaleOnNetworkError); `prev` of another day is not kept.
 */
export function nextTodayList<E extends { account_id: string }>(
  prev: (TodayList<E> & { day: number }) | null,
  res: { events: E[]; errors: AccountErr[] },
  day: number,
  now: number,
): TodayList<E> & { day: number } {
  const kept = keepStaleOnNetworkError(prev && prev.day === day ? prev : null, res)
  return {
    events: kept.events,
    // While stale, the kept accounts count as loaded fine for the next merge (as the grid does).
    errors: kept.staleAt === null ? res.errors : res.errors.filter(e => e.code !== 'network'),
    ts: kept.staleAt ?? now,
    day,
  }
}

// ── When ────────────────────────────────────────────────────────────────────

/**
 * The detail's date line, i18n-free: one day with its times, one day all day, or a span
 * ("T4, 30/12 – T6, 01/01", times added when timed). The component words it.
 */
export type EventWhen =
  | { kind: 'timed'; day: Date; start: string; end: string }
  | { kind: 'allDay'; day: Date }
  | { kind: 'span'; from: Date; to: Date; fromTime: string | null; toTime: string | null }

export function eventWhen(ev: { start: string; end: string; all_day: boolean }): EventWhen {
  const { start, end, allDay } = parseEventTime(ev)
  if (allDay) {
    return startOfDay(start).getTime() === startOfDay(end).getTime()
      ? { kind: 'allDay', day: start }
      : { kind: 'span', from: start, to: end, fromTime: null, toTime: null }
  }
  // Ending at 00:00 the next day is still one day ("22:00 – 00:00").
  const lastMoment = end.getTime() > start.getTime() ? new Date(end.getTime() - 1) : start
  if (startOfDay(start).getTime() === startOfDay(lastMoment).getTime()) {
    return { kind: 'timed', day: start, start: hhmm(start), end: hhmm(end) }
  }
  return { kind: 'span', from: start, to: end, fromTime: hhmm(start), toTime: hhmm(end) }
}

function offsetName(date: Date, timeZone: string | undefined): string {
  const parts = new Intl.DateTimeFormat('en-US', { timeZone, timeZoneName: 'shortOffset' }).formatToParts(date)
  return parts.find(p => p.type === 'timeZoneName')?.value ?? ''
}

function wallTime(date: Date, timeZone: string): string {
  const parts = new Intl.DateTimeFormat('en-GB', { timeZone, hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }).formatToParts(date)
  const get = (type: string) => parts.find(p => p.type === type)?.value ?? '00'
  return `${get('hour')}:${get('minute')}`
}

/**
 * The event's own times when its time zone is at another offset than this machine at
 * its start ("09:00 – 10:00 (GMT-5)"); null for all-day, no zone, an unknown zone, or the same offset.
 * `machineZone` is for tests; the app passes none (this machine's zone).
 */
export function originalTime(
  ev: { start: string; end: string; all_day: boolean; time_zone: string | null },
  machineZone?: string,
): { start: string; end: string; offset: string } | null {
  if (ev.all_day || !ev.time_zone) return null
  const { start, end } = parseEventTime(ev)
  let offset: string
  try {
    offset = offsetName(start, ev.time_zone)
  } catch {
    return null // a zone this engine does not know: no second line rather than a wrong one
  }
  if (!offset || offset === offsetName(start, machineZone)) return null
  return { start: wallTime(start, ev.time_zone), end: wallTime(end, ev.time_zone), offset }
}
