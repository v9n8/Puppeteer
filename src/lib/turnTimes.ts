// The times on the row under a chat turn (components/sessions/TurnTime.vue):
// when the question was sent, how long the answer took and when it finished.
// Pure (no Vue / i18n imports) so it can be unit-tested with `node --test`.
// Local time of the machine, in the app's one date format (lib/dateFormat).

import { formatDateTime, formatDateTimeFull, formatTime } from './dateFormat.ts'
import { formatActivityDuration } from './turnActivity.ts'

/** What a time label shows, and the full date and time its hover names (absent = no hover). */
export interface TurnTimeLabel {
  text: string
  full?: string
}

const sameDay = (a: Date, b: Date) =>
  a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate()

/** A question's time: `HH:mm` today, `dd/MM/yyyy HH:mm` on another day. Null without a time. */
export function promptTime(at: number | undefined, now: Date = new Date()): TurnTimeLabel | null {
  if (at === undefined) return null
  const d = new Date(at)
  if (Number.isNaN(d.getTime())) return null
  return { text: sameDay(d, now) ? formatTime(d) : formatDateTime(d), full: formatDateTimeFull(d) }
}

/**
 * An answer's length (`2m 41s`), with its finish time on hover when it is known.
 * Null without a length: the label never shows a clock time of its own.
 */
export function answerTime(durationMs: number | undefined, endedAt: number | undefined): TurnTimeLabel | null {
  if (durationMs === undefined || !Number.isFinite(durationMs) || durationMs < 0) return null
  const full = endedAt === undefined ? '' : formatDateTimeFull(endedAt)
  return full ? { text: formatActivityDuration(durationMs), full } : { text: formatActivityDuration(durationMs) }
}
