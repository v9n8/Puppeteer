// Snooze a session (TU-11): the times the session menu offers, built in local time,
// and what goes to the backend (`runs::snooze`, which stores UTC). Pure: `node --test`
// can load it.
import type { WeekStart } from './weekStart.ts'
import { formatDateTime, formatTime } from './dateFormat.ts'

/** Sent by the backend to every window when a run's snooze changed. */
export const RUN_SNOOZE_EVENT = 'run:snooze'

export interface RunSnoozePayload {
  run_id: string
  project_id: string
  /** When it comes back (UTC ISO); null once it is not snoozed. */
  snoozed_until: string | null
}

/** What `set_run_snooze` changed, with what an Undo puts back. */
export interface SnoozeChange extends RunSnoozePayload {
  previous_until: string | null
  was_unread: boolean
  /** The unread stamp the snooze cleared; Undo writes it back as it was (not a mark by hand). */
  previous_unread_at: string | null
}

/** The arguments of `undo_run_snooze` for `change`: put back what the snooze replaced. */
export function undoSnoozeArgs(change: SnoozeChange): { runId: string; previousUntil: string | null; previousUnreadAt: string | null } {
  return { runId: change.run_id, previousUntil: change.previous_until, previousUnreadAt: change.previous_unread_at }
}

export type SnoozePreset = 'hour' | 'afternoon' | 'tomorrow' | 'nextWeek'

export interface SnoozeOption {
  preset: SnoozePreset
  at: Date
}

/** "This afternoon" and its cut-off: hidden once this hour has come. */
export const AFTERNOON_HOUR = 17
/** "Tomorrow" and "next week" come back at this hour. */
export const MORNING_HOUR = 9

/** Day `d` + `days` at `hour`:00 local; built from the parts so a DST change keeps the hour. */
function dayAt(d: Date, days: number, hour: number): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days, hour, 0)
}

/**
 * The menu's times at `now`: in 1 hour, this afternoon (only before 17:00), tomorrow
 * 09:00, and the next `weekStart` day 09:00 (always 1–7 days ahead).
 */
export function snoozePresets(now: Date, weekStart: WeekStart): SnoozeOption[] {
  const hour = new Date(now.getTime() + 60 * 60 * 1000)
  hour.setSeconds(0, 0)
  const options: SnoozeOption[] = [{ preset: 'hour', at: hour }]
  if (now.getHours() < AFTERNOON_HOUR) options.push({ preset: 'afternoon', at: dayAt(now, 0, AFTERNOON_HOUR) })
  options.push({ preset: 'tomorrow', at: dayAt(now, 1, MORNING_HOUR) })
  const ahead = (weekStart - now.getDay() + 7) % 7 || 7
  options.push({ preset: 'nextWeek', at: dayAt(now, ahead, MORNING_HOUR) })
  return options
}

/** A picked `YYYY-MM-DD` and `HH:mm` as a local time; null when either is missing or not a real date. */
export function customSnoozeAt(ymd: string, hm: string): Date | null {
  const d = /^(\d{4})-(\d{2})-(\d{2})$/.exec(ymd)
  const t = /^(\d{2}):(\d{2})$/.exec(hm)
  if (!d || !t) return null
  const [year, month, day, hours, minutes] = [+d[1], +d[2] - 1, +d[3], +t[1], +t[2]]
  if (hours > 23 || minutes > 59) return null
  const at = new Date(year, month, day, hours, minutes)
  return at.getMonth() === month && at.getDate() === day ? at : null
}

/** Only a time after `now` can be a snooze. */
export function isFutureSnooze(at: Date | null, now: Date): at is Date {
  return !!at && at.getTime() > now.getTime()
}

/** The form `set_run_snooze` takes (UTC ISO); the backend stores it to the second. */
export function snoozeIso(at: Date): string {
  return at.toISOString()
}

/** The due time as a row shows it: `HH:mm` today, `dd/MM/yyyy HH:mm` on another day. */
export function snoozeDueLabel(until: string, now: Date = new Date()): string {
  const at = new Date(until)
  if (Number.isNaN(at.getTime())) return ''
  const today = at.getFullYear() === now.getFullYear() && at.getMonth() === now.getMonth() && at.getDate() === now.getDate()
  return today ? formatTime(at) : formatDateTime(at)
}
