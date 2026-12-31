// View maths of the Calendar screen: Week / Month (the user's choice, kept per window)
// and the list a narrow window always shows, the period each one loads and steps by,
// which events cover which day, and roving focus in the grids.
// Pure: no Vue, Tauri or `@/` imports, so `node --test` can load it.
import { addDays, minutesOfDay, monthGridBounds, startOfDay, startOfWeek } from './calendar.ts'
import { allDayByDay } from './calendarAllDay.ts'
import type { WeekStart } from './weekStart.ts'

/** The window is narrower than 1000 px (also the detached window): always the list, no Week / Month. */
export const CALENDAR_NARROW_QUERY = '(max-width: 999px)'

/** localStorage key of the chosen view; a per-window convenience, not an app setting. */
export const VIEW_MODE_KEY = 'puppeteer.calendar.viewMode'

/** Days the list shows from its anchor day. */
export const AGENDA_DAYS = 14

export type ViewMode = 'week' | 'month'
/** What is on screen: the chosen view, or the list in a narrow window. */
export type DisplayMode = ViewMode | 'agenda'

export function parseViewMode(raw: unknown): ViewMode {
  return raw === 'month' ? 'month' : 'week'
}

/** The stored view; anything unreadable (unset, garbage, no storage, storage refusing) is Week. */
export function loadViewMode(storage: { getItem(key: string): string | null } | null): ViewMode {
  if (!storage) return 'week'
  try {
    return parseViewMode(storage.getItem(VIEW_MODE_KEY))
  } catch {
    return 'week'
  }
}

/** False when there is no storage or it refused the write (private mode, quota): the caller logs it. */
export function saveViewMode(storage: { setItem(key: string, value: string): void } | null, mode: ViewMode): boolean {
  if (!storage) return false
  try {
    storage.setItem(VIEW_MODE_KEY, mode)
    return true
  } catch {
    return false
  }
}

/** [start, endExclusive) the screen loads for `anchor`: the week, the 42-day month grid, or the list's days. */
export function periodBounds(anchor: Date, mode: DisplayMode, ws: WeekStart): { start: Date; end: Date } {
  if (mode === 'week') {
    const start = startOfWeek(anchor, ws)
    return { start, end: addDays(start, 7) }
  }
  if (mode === 'month') return monthGridBounds(anchor, ws)
  const start = startOfDay(anchor)
  return { start, end: addDays(start, AGENDA_DAYS) }
}

/** The anchor one period earlier (-1) or later (1). Calendar days, so a DST night does not shift it. */
export function stepAnchor(anchor: Date, mode: DisplayMode, dir: -1 | 1): Date {
  if (mode === 'week') return addDays(anchor, dir * 7)
  // The 1st, so stepping from the 31st never skips a short month.
  if (mode === 'month') return new Date(anchor.getFullYear(), anchor.getMonth() + dir, 1)
  return addDays(anchor, dir * AGENDA_DAYS)
}

/** Days the month picker tints as "being viewed": the week, the month itself (not its padding days), or the list's days. */
export function highlightRange(anchor: Date, mode: DisplayMode, ws: WeekStart): { start: Date; end: Date } {
  if (mode !== 'month') return periodBounds(anchor, mode, ws)
  return { start: new Date(anchor.getFullYear(), anchor.getMonth(), 1), end: new Date(anchor.getFullYear(), anchor.getMonth() + 1, 1) }
}

/** What the header's period label names: the anchor's month (Week and Month), or the list's first and last day. */
export type PeriodLabel =
  | { kind: 'month'; year: number; month: number }
  | { kind: 'range'; start: Date; last: Date }

export function periodLabel(anchor: Date, mode: DisplayMode, ws: WeekStart): PeriodLabel {
  if (mode !== 'agenda') return { kind: 'month', year: anchor.getFullYear(), month: anchor.getMonth() + 1 }
  const { start, end } = periodBounds(anchor, mode, ws)
  return { kind: 'range', start, last: addDays(end, -1) }
}

const two = (n: number) => String(n).padStart(2, '0')

/** `{ d, m }` for the `calendarViews.dayMonth` message ("30/12"): Intl's 2-digit vi date is "30-12". */
export function dayMonthParams(date: Date): { d: string; m: string } {
  return { d: two(date.getDate()), m: two(date.getMonth() + 1) }
}

/** `HH:mm`, 24 h as everywhere on the Calendar screen. */
export function hhmm(date: Date): string {
  return `${two(date.getHours())}:${two(date.getMinutes())}`
}

/** An event as the grids parse it (`parseEventTime`): an all-day `end` is its last covered day. */
export interface CoverageItem {
  allDay: boolean
  start: Date
  end: Date
}

/**
 * For each day (local midnights), every item covering it, input order kept. A timed item
 * covers a day it overlaps: one ending at exactly 00:00 does not reach the next day, and a
 * zero-length one sits on its start day.
 */
export function dayCoverage<T extends CoverageItem>(items: T[], days: Date[]): T[][] {
  const allDay = allDayByDay(items, days).map(list => new Set(list))
  return days.map((day, i) => {
    const dayStart = day.getTime()
    const dayEnd = addDays(day, 1).getTime()
    return items.filter(p => {
      if (p.allDay) return allDay[i].has(p)
      const s = p.start.getTime()
      const e = p.end.getTime()
      if (e <= s) return s >= dayStart && s < dayEnd
      return s < dayEnd && e > dayStart
    })
  })
}

/** The part of a timed item inside `day`, in wall-clock minutes; `fromPrevDay` when it began on an earlier day. */
export interface DaySegment {
  startMin: number
  endMin: number
  fromPrevDay: boolean
}

const DAY_MIN = 24 * 60

export function timedSegments(item: Pick<CoverageItem, 'start' | 'end'>, day: Date): DaySegment {
  const dayStart = startOfDay(day)
  const dayEnd = addDays(dayStart, 1)
  const fromPrevDay = item.start < dayStart
  const startMin = fromPrevDay ? 0 : minutesOfDay(item.start)
  // No length: a short block so it can still be seen and clicked.
  if (item.end <= item.start) return { startMin, endMin: Math.min(DAY_MIN, startMin + 30), fromPrevDay }
  const endMin = item.end >= dayEnd ? DAY_MIN : minutesOfDay(item.end)
  return { startMin, endMin, fromPrevDay }
}

const MOVES: Record<string, [number, number]> = {
  ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1],
}

/**
 * Roving focus in a grid of `cols` × `rows` cells numbered row by row: the next cell for an
 * arrow key, or null for any other key. ←/→ run on into the previous / next row when `wrap`
 * (a month, read like text), else stop at the row's edge (a week: a row is one hour); every
 * move stops at the grid's edge.
 */
export function moveSlot(index: number, key: string, cols: number, rows: number, wrap: boolean): number | null {
  const move = MOVES[key]
  if (!move) return null
  const [dx, dy] = move
  const next = index + dx + dy * cols
  if (next < 0 || next >= cols * rows) return index
  if (dx && !wrap && Math.floor(next / cols) !== Math.floor(index / cols)) return index
  return next
}
