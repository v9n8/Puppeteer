// Month grid maths for the calendars, on local `YYYY-MM-DD` strings.
// Pure: no Vue, Tauri or `@/` imports, so `node --test` can load it.
import type { WeekStart } from './weekStart.ts'

/** i18n keys of the short weekday labels; index = JS `Date#getDay()`. */
export const WEEKDAY_KEYS = ['sun', 'mon', 'tue', 'wed', 'thu', 'fri', 'sat'] as const
export type WeekdayKey = (typeof WEEKDAY_KEYS)[number]

/** A weekday as a 0–6 index. */
export type DayIndex = 0 | 1 | 2 | 3 | 4 | 5 | 6

/** `month` is 1–12, as in `YYYY-MM-DD`. */
export interface YearMonth { year: number; month: number }

const two = (n: number) => String(n).padStart(2, '0')

/** A local date; `setFullYear` keeps years 0–99 from turning into 1900–1999. */
function localDate(year: number, month: number, day: number): Date {
  const d = new Date(2000, 0, 1)
  d.setFullYear(year, month - 1, day)
  return d
}

function ymdOf(d: Date): string {
  return `${String(d.getFullYear()).padStart(4, '0')}-${two(d.getMonth() + 1)}-${two(d.getDate())}`
}

function parts(ymd: string): [number, number, number] {
  const [y, m, d] = ymd.split('-').map(Number)
  return [y, m, d]
}

/** `getDay()` of each column, left to right. */
export function weekdayOrder(ws: WeekStart): number[] {
  return Array.from({ length: 7 }, (_, i) => (ws + i) % 7)
}

/** Cells before the 1st of a month whose 1st falls on `firstDow`. */
export function leadDays(firstDow: number, ws: WeekStart): number {
  return (firstDow - ws + 7) % 7
}

/** Always 42 cells (6 weeks), so the popover keeps one height. */
export function monthGrid(year: number, month: number, ws: WeekStart): { ymd: string; inMonth: boolean }[] {
  const lead = leadDays(localDate(year, month, 1).getDay(), ws)
  return Array.from({ length: 42 }, (_, i) => {
    const d = localDate(year, month, 1 - lead + i)
    return { ymd: ymdOf(d), inMonth: d.getMonth() === month - 1 }
  })
}

export function shiftMonth(ym: YearMonth, months: number): YearMonth {
  const total = ym.year * 12 + ym.month - 1 + months
  return { year: Math.floor(total / 12), month: (((total % 12) + 12) % 12) + 1 }
}

export function weekdayOf(ymd: string): number {
  return localDate(...parts(ymd)).getDay()
}

export function addDays(ymd: string, days: number): string {
  const [y, m, d] = parts(ymd)
  return ymdOf(localDate(y, m, d + days))
}

export function monthOf(ymd: string): YearMonth {
  const [year, month] = parts(ymd)
  return { year, month }
}

export function todayYmd(now: Date = new Date()): string {
  return ymdOf(now)
}

/**
 * radix-vue's `weekStartsOn` counts from the LOCALE's first weekday, not from Sunday
 * (radix-vue 1.9 `getDayOfWeek(date, locale)`), so the same number means Monday in en-US
 * and Tuesday in vi-VN. `localeMondayIndex` is that locale's index of Monday.
 * Re-check this after a radix-vue upgrade.
 */
export function radixWeekStartsOn(ws: WeekStart, localeMondayIndex: number): DayIndex {
  // `% 7` keeps it in 0–6, the union radix-vue's prop is typed with.
  return (ws === 1 ? localeMondayIndex % 7 : (localeMondayIndex + 6) % 7) as DayIndex
}
