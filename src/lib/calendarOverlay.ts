// The Calendar screen's "From Puppeteer" layer: the next run of each schedule and the
// due date of each note, drawn read-only on the week / month grid. Off until the user
// ticks it in the "Calendars ▾" picker; the ticks live in the same saved list as the
// Google calendars (`calendar.shown_calendars`) under ids no Google calendar can have.
// Pure: no Vue, Tauri or `@/` imports, so `node --test` can load it.
import { addDays, fmtLocal } from './calendar.ts'

export const OVERLAY_SCHEDULES = 'puppeteer|schedules'
export const OVERLAY_NOTES = 'puppeteer|notes'
const OVERLAY_IDS = [OVERLAY_SCHEDULES, OVERLAY_NOTES]

/** Length drawn for a timed item: a run or a deadline is a moment, not a span. */
const BLOCK_MS = 30 * 60_000

/**
 * One item of the layer. `start` / `end` / `all_day` have the shape `parseEventTime` reads
 * (an all-day `end` is exclusive), so the grids place it like an event. Never a `CalEvent`:
 * it must not reach reminders, edit, RSVP or the event panel.
 */
export interface CalendarOverlayItem {
  kind: 'schedule' | 'note'
  /** The schedule's or the note's id. */
  id: string
  /** Schedule name / note title; a note may have none. */
  name: string
  start: string
  end: string
  all_day: boolean
  /** A note marked done: still shown, dimmed. */
  done: boolean
}

export interface OverlayFlags {
  schedules: boolean
  notes: boolean
}

export type OverlayGroupState = 'all' | 'some' | 'none'

/** The fields of a schedule (lib/schedules `Schedule`) the layer reads. */
export interface OverlaySchedule {
  id: string
  name: string
  enabled: boolean
  proposed: boolean
  /** RFC3339 (UTC) */
  next_run_at: string | null
}

/** The fields of a note (store `Note`) the layer reads. */
export interface OverlayNote {
  id: string
  title: string
  /** Local `YYYY-MM-DD` */
  due_date: string | null
  /** Local `HH:mm`, only with a date */
  due_time: string | null
  status: string | null
}

export interface OverlayRange {
  start: Date
  end: Date
}

/** Which parts the saved list turns on. Absent list or no reserved id: nothing (off by default). */
export function overlayFlags(shown: readonly string[] | null): OverlayFlags {
  return {
    schedules: !!shown?.includes(OVERLAY_SCHEDULES),
    notes: !!shown?.includes(OVERLAY_NOTES),
  }
}

/** The group row's tick: both parts, one of them (the dash), or none. */
export function overlayGroupState(shown: readonly string[] | null): OverlayGroupState {
  const { schedules, notes } = overlayFlags(shown)
  if (schedules && notes) return 'all'
  return schedules || notes ? 'some' : 'none'
}

/**
 * Next saved list after ticking one part (or the group: both). Every other entry, the Google
 * calendars included, is kept; an absent list stays "Google's choice" for every account, as
 * ids of this layer name no account. Sorted and unique, like the picker's own writes.
 */
export function toggleOverlayIds(
  shown: readonly string[] | null,
  part: 'schedules' | 'notes' | 'group',
  on: boolean,
): string[] {
  const ids = part === 'group' ? OVERLAY_IDS : [part === 'schedules' ? OVERLAY_SCHEDULES : OVERLAY_NOTES]
  const kept = (shown ?? []).filter(e => !ids.includes(e))
  return [...new Set(on ? [...kept, ...ids] : kept)].sort()
}

const inRange = (t: number, range: OverlayRange) => t >= range.start.getTime() && t < range.end.getTime()

/**
 * The next run of each schedule that will run, inside `[range.start, range.end)`. Only the next
 * run: the app has no helper that expands a schedule's later runs. Switched-off and proposed
 * schedules do not run, so they are not drawn.
 */
export function scheduleItems(list: readonly OverlaySchedule[], range: OverlayRange): CalendarOverlayItem[] {
  const out: CalendarOverlayItem[] = []
  for (const s of list) {
    if (!s.enabled || s.proposed || !s.next_run_at) continue
    const at = new Date(s.next_run_at).getTime()
    if (Number.isNaN(at) || !inRange(at, range)) continue
    out.push({
      kind: 'schedule',
      id: s.id,
      name: s.name,
      start: new Date(at).toISOString(),
      end: new Date(at + BLOCK_MS).toISOString(),
      all_day: false,
      done: false,
    })
  }
  return out
}

const DATE_RE = /^\d{4}-\d{2}-\d{2}$/
const TIME_RE = /^([01]\d|2[0-3]):[0-5]\d$/

/**
 * Each note due inside the range: a date alone is an all-day item (exclusive end the next day),
 * a date with a time a timed one at that local time. Done notes stay, flagged `done`.
 */
export function noteItems(list: readonly OverlayNote[], range: OverlayRange): CalendarOverlayItem[] {
  const out: CalendarOverlayItem[] = []
  for (const n of list) {
    if (!n.due_date || !DATE_RE.test(n.due_date)) continue
    const day = new Date(`${n.due_date}T00:00:00`)
    if (Number.isNaN(day.getTime())) continue
    const base = { kind: 'note' as const, id: n.id, name: n.title, done: n.status === 'done' }
    if (n.due_time && TIME_RE.test(n.due_time)) {
      const at = new Date(`${n.due_date}T${n.due_time}:00`)
      if (!inRange(at.getTime(), range)) continue
      out.push({ ...base, start: at.toISOString(), end: new Date(at.getTime() + BLOCK_MS).toISOString(), all_day: false })
      continue
    }
    // The all-day item covers the whole day, so it shows when the day overlaps the range.
    if (day.getTime() >= range.end.getTime() || addDays(day, 1).getTime() <= range.start.getTime()) continue
    out.push({ ...base, start: n.due_date, end: fmtLocal(addDays(day, 1)), all_day: true })
  }
  return out
}

/**
 * Month "+N": the day list holds events only (it can edit them), so it helps only when an
 * event is among the chips past the first `shown`; when only layer items are hidden, the
 * week shows them all.
 */
export function moreShowsDayList(cell: readonly { ev?: unknown }[], shown: number): boolean {
  return cell.slice(shown).some(c => !!c.ev)
}

/** Everything the layer draws for the ticked parts; nothing when neither is ticked. */
export function overlayItemsFor(
  flags: OverlayFlags,
  schedules: readonly OverlaySchedule[],
  notes: readonly OverlayNote[],
  range: OverlayRange,
): CalendarOverlayItem[] {
  return [
    ...(flags.schedules ? scheduleItems(schedules, range) : []),
    ...(flags.notes ? noteItems(notes, range) : []),
  ]
}
