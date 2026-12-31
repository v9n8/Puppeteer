// The list a narrow Calendar window shows (components/calendar/CalendarAgenda.vue):
// events grouped by day and the one short line under each title.
// Pure: no Vue, Tauri or `@/` imports, so `node --test` can load it.
import { addDays, parseEventTime, sameDay, startOfDay } from './calendar.ts'
import { isOngoing } from './calendarNow.ts'
import { dayCoverage } from './calendarViews.ts'

interface AgendaEvent {
  start: string
  end: string
  all_day: boolean
}

export interface AgendaRow<E> {
  ev: E
  start: Date
  end: Date
  allDay: boolean
}

export interface AgendaGroup<E> {
  /** Local midnight of the day. */
  day: Date
  /** Named "Today" / "Tomorrow" in the heading; null for any other day. */
  rel: 'today' | 'tomorrow' | null
  rows: AgendaRow<E>[]
}

/**
 * Days of [bounds.start, bounds.end) that have events, in order; an event covering several
 * days is listed under each. In a day: all-day first, then by start.
 */
export function agendaGroups<E extends AgendaEvent>(
  events: E[],
  bounds: { start: Date; end: Date },
  now: Date,
): AgendaGroup<E>[] {
  const days: Date[] = []
  for (let d = startOfDay(bounds.start); d < bounds.end; d = addDays(d, 1)) days.push(d)
  const rows: AgendaRow<E>[] = events.map(ev => ({ ev, ...parseEventTime(ev) }))
  const tomorrow = addDays(startOfDay(now), 1)
  return dayCoverage(rows, days)
    .map((list, i) => ({
      day: days[i],
      rel: sameDay(days[i], now) ? 'today' as const : sameDay(days[i], tomorrow) ? 'tomorrow' as const : null,
      rows: [...list].sort((a, b) => Number(b.allDay) - Number(a.allDay) || a.start.getTime() - b.start.getTime()),
    }))
    .filter(g => g.rows.length > 0)
}

/** "Starts in N min" is shown up to this many minutes ahead. */
export const STARTS_SOON_MIN = 60

export type AgendaSubtitle =
  | { kind: 'past' }
  | { kind: 'ongoing' }
  | { kind: 'startsIn'; minutes: number }
  | { kind: 'recurring' }
  | { kind: 'location'; text: string }
  | { kind: 'calendar'; text: string }

/** Has the whole event ended? An all-day event ends at midnight after its last day. */
export function isPast(ev: AgendaEvent, now: Date): boolean {
  const { end, allDay } = parseEventTime(ev)
  return (allDay ? addDays(end, 1) : end).getTime() <= now.getTime()
}

/**
 * The line under a title, first match wins: past · happening now · starts within the hour ·
 * repeats (an instance carries only its series id, not the rule, so not "weekly") ·
 * location · calendar name.
 */
export function agendaSubtitle(
  ev: AgendaEvent & { recurring_event_id: string | null; location: string | null; calendar_summary: string },
  now: Date,
): AgendaSubtitle {
  if (isPast(ev, now)) return { kind: 'past' }
  if (isOngoing(ev, now)) return { kind: 'ongoing' }
  if (!ev.all_day) {
    const minutes = Math.ceil((parseEventTime(ev).start.getTime() - now.getTime()) / 60000)
    if (minutes > 0 && minutes <= STARTS_SOON_MIN) return { kind: 'startsIn', minutes }
  }
  if (ev.recurring_event_id) return { kind: 'recurring' }
  if (ev.location) return { kind: 'location', text: ev.location }
  return { kind: 'calendar', text: ev.calendar_summary }
}
