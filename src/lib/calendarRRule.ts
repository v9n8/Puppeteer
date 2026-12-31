// The event editor's "Repeat" choices and the RRULE line Google stores for
// them. The start is the date typed in the editor (`YYYY-MM-DD`) and the zone
// picked there, not the machine's: "weekly" repeats on the typed weekday and a
// timed end date is that day's end in the picked zone (RFC 5545 wants UTC).
// Pure: `node --test` can load it.
import { parseDateTime, toZoned } from '@internationalized/date'

export type Weekday = 'MO' | 'TU' | 'WE' | 'TH' | 'FR' | 'SA' | 'SU'

/** Sunday first, as `Date#getDay()` counts. */
export const WEEKDAYS: readonly Weekday[] = ['SU', 'MO', 'TU', 'WE', 'TH', 'FR', 'SA']

export type RecurrenceEnd = { kind: 'never' } | { kind: 'count'; count: number } | { kind: 'until'; date: string }

export type RecurrencePreset = 'none' | 'daily' | 'weekly' | 'monthly' | 'custom'

export interface RecurrenceChoice {
  preset: RecurrencePreset
  /** Custom only: the weekdays; none = the start's. */
  days: Weekday[]
  /** Custom only. */
  end: RecurrenceEnd
  /** Custom only: a rule the choices cannot express, sent as typed. */
  raw: string
}

export function noRecurrence(): RecurrenceChoice {
  return { preset: 'none', days: [], end: { kind: 'never' }, raw: '' }
}

/** Weekday of a `YYYY-MM-DD` date (calendar arithmetic, no zone involved). */
export function weekdayOf(date: string): Weekday {
  const [y, m, d] = date.split('-').map(Number)
  return WEEKDAYS[new Date(Date.UTC(y, m - 1, d)).getUTCDay()]
}

const MO_FIRST: readonly Weekday[] = ['MO', 'TU', 'WE', 'TH', 'FR', 'SA', 'SU']
const sortDays = (days: Weekday[]): Weekday[] => MO_FIRST.filter(d => days.includes(d))

const two = (n: number) => String(n).padStart(2, '0')
const DATE = /^\d{4}-\d{2}-\d{2}$/

/** The UNTIL value: an all-day rule takes the date, a timed one the end of that day in `timeZone`, as UTC. */
export function untilValue(date: string, allDay: boolean, timeZone: string): string {
  if (allDay) return date.replace(/-/g, '')
  const at = toZoned(parseDateTime(`${date}T23:59:59`), timeZone, 'compatible').toDate()
  return (
    `${at.getUTCFullYear()}${two(at.getUTCMonth() + 1)}${two(at.getUTCDate())}` +
    `T${two(at.getUTCHours())}${two(at.getUTCMinutes())}${two(at.getUTCSeconds())}Z`
  )
}

/** The date of an UNTIL value: `YYYYMMDD`, or a UTC time read back in `timeZone`. */
function untilDate(value: string, timeZone: string): string | null {
  const m = value.match(/^(\d{4})(\d{2})(\d{2})(?:T(\d{2})(\d{2})(\d{2})Z)?$/)
  if (!m) return null
  if (!m[4]) return `${m[1]}-${m[2]}-${m[3]}`
  const at = new Date(Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +m[6]))
  // en-CA formats a date as YYYY-MM-DD.
  return new Intl.DateTimeFormat('en-CA', { timeZone, year: 'numeric', month: '2-digit', day: '2-digit' }).format(at)
}

/** The RRULE line for a choice, or null when it does not repeat. */
export function buildRRule(c: RecurrenceChoice, startDate: string, allDay: boolean, timeZone: string): string | null {
  switch (c.preset) {
    case 'none':
      return null
    case 'daily':
      return 'RRULE:FREQ=DAILY'
    case 'weekly':
      return `RRULE:FREQ=WEEKLY;BYDAY=${weekdayOf(startDate)}`
    case 'monthly':
      return 'RRULE:FREQ=MONTHLY'
  }
  if (c.raw.trim()) return c.raw.trim()
  const days = c.days.length ? sortDays(c.days) : [weekdayOf(startDate)]
  let rule = `RRULE:FREQ=WEEKLY;BYDAY=${days.join(',')}`
  if (c.end.kind === 'count') rule += `;COUNT=${c.end.count}`
  // A cleared end date is left out here; `recurrenceProblem` blocks the save.
  else if (c.end.kind === 'until' && DATE.test(c.end.date)) rule += `;UNTIL=${untilValue(c.end.date, allDay, timeZone)}`
  return rule
}

/**
 * The choice a simple rule reads as, or null when the choices cannot express
 * it (an interval, month days, both COUNT and UNTIL, …): the caller keeps it raw.
 */
export function parseRRule(line: string, startDate: string, timeZone: string): RecurrenceChoice | null {
  const body = line.trim().replace(/^RRULE:/i, '')
  if (!body) return null
  const parts = new Map<string, string>()
  for (const part of body.split(';')) {
    const [key, value, extra] = part.split('=')
    if (!key || value === undefined || extra !== undefined || parts.has(key.toUpperCase())) return null
    parts.set(key.toUpperCase(), value.toUpperCase())
  }
  if (parts.get('INTERVAL') === '1') parts.delete('INTERVAL')
  const freq = parts.get('FREQ')
  parts.delete('FREQ')
  const base = noRecurrence()
  if ((freq === 'DAILY' || freq === 'MONTHLY') && parts.size === 0) {
    return { ...base, preset: freq === 'DAILY' ? 'daily' : 'monthly' }
  }
  if (freq !== 'WEEKLY') return null

  const byday = parts.get('BYDAY')
  parts.delete('BYDAY')
  const days = byday === undefined ? [] : byday.split(',')
  if (!days.every((d): d is Weekday => (WEEKDAYS as readonly string[]).includes(d))) return null
  const count = parts.get('COUNT')
  const until = parts.get('UNTIL')
  parts.delete('COUNT')
  parts.delete('UNTIL')
  if (parts.size > 0 || (count !== undefined && until !== undefined)) return null

  let end: RecurrenceEnd = { kind: 'never' }
  if (count !== undefined) {
    if (!/^[1-9]\d*$/.test(count)) return null
    end = { kind: 'count', count: Number(count) }
  } else if (until !== undefined) {
    const date = untilDate(until, timeZone)
    if (!date) return null
    end = { kind: 'until', date }
  }
  const start = weekdayOf(startDate)
  const onStartDay = days.length === 0 || (days.length === 1 && days[0] === start)
  if (onStartDay && end.kind === 'never') return { ...base, preset: 'weekly' }
  return { ...base, preset: 'custom', days: sortDays(days.length ? days : [start]), end }
}

/** Why a choice cannot be saved, or null: a raw rule must be an RRULE line, a count a whole number ≥ 1, an end date set. */
export function recurrenceProblem(c: RecurrenceChoice, startDate: string): 'raw' | 'count' | 'until' | null {
  if (c.preset !== 'custom') return null
  if (c.raw.trim()) return /^RRULE:/i.test(c.raw.trim()) ? null : 'raw'
  if (c.end.kind === 'count' && !(Number.isInteger(c.end.count) && c.end.count >= 1)) return 'count'
  if (c.end.kind === 'until' && !(c.end.date && c.end.date >= startDate)) return 'until'
  return null
}

/** Compare key of a choice: the fields a preset does not use are left out. */
export function recurrenceKey(c: RecurrenceChoice): string {
  if (c.preset !== 'custom') return c.preset
  if (c.raw.trim()) return `raw ${c.raw.trim()}`
  const end = c.end.kind === 'count' ? `count ${c.end.count}` : c.end.kind === 'until' ? `until ${c.end.date}` : 'never'
  return `custom ${sortDays(c.days).join(',')} ${end}`
}
