// Time-zone text of the event editor: "Ho Chi Minh (GMT+7)", the zone list
// filter, and the event's own times when it runs in another zone. Intl has no
// localised city names, so the place is the IANA id's last part.
// Pure: `node --test` can load it.
import { parseDateTime, toZoned } from '@internationalized/date'

/** The machine's zone. */
export function localTimeZone(): string {
  return Intl.DateTimeFormat().resolvedOptions().timeZone
}

// 'shortOffset' and `supportedValuesOf` are newer than the project's TS lib (ES2020); every
// WebView the app runs in has them.
const OFFSET_NAME = { timeZoneName: 'shortOffset' } as unknown as Intl.DateTimeFormatOptions
type IntlWithZones = typeof Intl & { supportedValuesOf?: (key: 'timeZone') => string[] }

/** Every zone Intl knows. */
export function allTimeZones(): string[] {
  return (Intl as IntlWithZones).supportedValuesOf?.('timeZone') ?? []
}

/** "GMT+7", "GMT-4", "GMT+5:30" or "GMT" for `timeZone` at `at` (DST applies); '' for an unknown zone. */
export function tzOffsetLabel(timeZone: string, at: Date): string {
  try {
    const part = new Intl.DateTimeFormat('en-US', { ...OFFSET_NAME, timeZone })
      .formatToParts(at)
      .find(p => p.type === 'timeZoneName')?.value
    if (!part) return ''
    return part === 'GMT+0' || part === 'UTC' ? 'GMT' : part
  } catch {
    return '' // RangeError: not a zone Intl knows; the caller falls back to the machine's
  }
}

/** "Asia/Ho_Chi_Minh" → "Ho Chi Minh", "America/Argentina/Buenos_Aires" → "Buenos Aires". */
export function tzPlace(timeZone: string): string {
  return (timeZone.split('/').pop() ?? timeZone).replace(/_/g, ' ')
}

const norm = (s: string) => s.toLowerCase().replace(/_/g, ' ')

/** The zones whose id holds `query` (case-insensitive, `_` read as a space); all of them when it is blank. */
export function filterTimeZones(zones: readonly string[], query: string): string[] {
  const q = norm(query.trim())
  return q ? zones.filter(z => norm(z).includes(q)) : [...zones]
}

/** The instant a wall clock (`YYYY-MM-DD`, `HH:mm`) names in `timeZone`; a time in a DST gap moves later. */
export function zonedInstant(date: string, time: string, timeZone: string): Date {
  return toZoned(parseDateTime(`${date}T${time}:00`), timeZone, 'compatible').toDate()
}

/** `HH:mm` of `at` in `timeZone`. */
export function hhmmIn(at: Date, timeZone: string): string {
  const parts = new Intl.DateTimeFormat('en-GB', { timeZone, hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }).formatToParts(at)
  const get = (type: string) => parts.find(p => p.type === type)?.value ?? '00'
  return `${get('hour')}:${get('minute')}`
}

export interface OriginalZoneNote {
  start: string
  end: string
  place: string
  offset: string
}

/**
 * The event's times in its own zone, shown when that zone's offset differs from
 * the picked one at the event's start; null for an all-day event, an unknown
 * zone, or the same offset (the times would read the same).
 */
export function originalZoneNote(
  eventZone: string | null,
  chosenZone: string,
  start: Date,
  end: Date,
): OriginalZoneNote | null {
  if (!eventZone) return null
  const offset = tzOffsetLabel(eventZone, start)
  if (!offset || offset === tzOffsetLabel(chosenZone, start)) return null
  return { start: hhmmIn(start, eventZone), end: hhmmIn(end, eventZone), place: tzPlace(eventZone), offset }
}
