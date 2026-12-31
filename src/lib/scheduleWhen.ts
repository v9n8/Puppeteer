// The schedule editor's "When it runs" section: pure helpers for its fields (every N
// minutes / hours, the list of times, the one-time date and time) and the preview line.
// No Vue / i18n imports, so `node --test` loads it (__tests__/scheduleWhen.test.mjs).

import { formatTime } from './dateFormat.ts'

/** Most times of day a daily / weekly schedule takes (backend `timing::MAX_TIMES`). */
export const MAX_TIMES = 12
/** The preview asks the backend once typing stops for this long. */
export const PREVIEW_DEBOUNCE_MS = 400

export type EveryUnit = 'minutes' | 'hours'

const two = (n: number) => String(n).padStart(2, '0')
const TIME_RE = /^([01]\d|2[0-3]):[0-5]\d$/

/** A stored interval as the editor shows it: whole hours in hours (240 → 4 h), anything else in minutes (90 → 90 min). */
export function splitMinutes(minutes: number): { n: number; unit: EveryUnit } {
  return minutes > 0 && minutes % 60 === 0 ? { n: minutes / 60, unit: 'hours' } : { n: minutes, unit: 'minutes' }
}

export function toMinutes(n: number, unit: EveryUnit): number {
  return unit === 'hours' ? n * 60 : n
}

/**
 * The list with one more time: an hour after the last valid one (wrapping past midnight),
 * moved on by an hour while it is taken. Unchanged at {@link MAX_TIMES}.
 */
export function addTime(times: readonly string[]): string[] {
  if (times.length >= MAX_TIMES) return [...times]
  const last = [...times].reverse().find((x) => TIME_RE.test(x))
  if (!last) return [...times, '09:00']
  const start = Number(last.slice(0, 2)) * 60 + Number(last.slice(3))
  // 24 hourly steps are 24 different times, so one is free while fewer than 12 are taken.
  for (let k = 1; k <= 24; k++) {
    const m = (start + k * 60) % (24 * 60)
    const next = `${two(Math.floor(m / 60))}:${two(m % 60)}`
    if (!times.includes(next)) return [...times, next]
  }
  return [...times]
}

/** The list without entry `i`; the last time left stays. */
export function removeTime(times: readonly string[], i: number): string[] {
  if (times.length <= 1 || i < 0 || i >= times.length) return [...times]
  return times.filter((_, j) => j !== i)
}

/** `YYYY-MM-DDTHH:MM` as the date and the time pickers hold it; a half-filled value keeps its half. */
export function splitOnce(at: string): { date: string; time: string } {
  const [date = '', time = ''] = at.split('T')
  return { date, time }
}

/** The pickers' date and time as `once_at`; '' when both are empty (a half stays invalid until both are set). */
export function joinOnce(date: string, time: string): string {
  return date || time ? `${date}T${time}` : ''
}

/**
 * Keeps only the answer to the newest preview call: `invalidate` on every timing change
 * (and on close) makes the calls started before it stale, even one that lands while the
 * next call still waits for its debounce.
 */
export function latestOnly() {
  let ticket = 0
  return {
    invalidate: () => {
      ticket++
    },
    /** A call starts: its answer counts while `isCurrent` says so. */
    start: () => ticket,
    isCurrent: (id: number) => id === ticket,
  }
}

/** One previewed slot (RFC 3339) on this machine's clock: `T5 31/12 08:30`; `dayLabel` names a weekday (0 = Sunday). */
export function previewStamp(iso: string, dayLabel: (day: number) => string): string {
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  return `${dayLabel(d.getDay())} ${two(d.getDate())}/${two(d.getMonth() + 1)} ${formatTime(d)}`
}

/** The preview line's i18n key (under `schedules.when.preview`) and params, from the next slots. */
export function previewLine(
  isos: readonly string[],
  dayLabel: (day: number) => string,
): { key: 'none' | 'next' | 'nextThen'; params: { first?: string; second?: string } } {
  const [first, second] = isos.map((iso) => previewStamp(iso, dayLabel))
  if (!first) return { key: 'none', params: {} }
  if (!second) return { key: 'next', params: { first } }
  return { key: 'nextThen', params: { first, second } }
}
