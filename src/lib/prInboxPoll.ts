// PR Inbox background check: the poll periods the Display popover offers, and
// the "Updated …" label. Pure (no Vue, no i18n), unit-tested with
// `node --test src/lib/__tests__/prInboxPoll.test.mjs`.

/** Setting key of the poll period, in minutes (src-tauri/src/pr_inbox `POLL_MINUTES_KEY`). */
export const POLL_MINUTES_SETTING = 'pr_inbox.poll_minutes'

/** Choices in the Display popover; 0 = off. */
export const POLL_MINUTE_OPTIONS = [0, 2, 5, 15, 30] as const
export type PollMinutes = (typeof POLL_MINUTE_OPTIONS)[number]

const DEFAULT_POLL_MINUTES: PollMinutes = 5

/** The stored value as a choice: missing or anything else reads as 5, like the
 * backend's `poll_period`. */
export function parsePollMinutes(raw: string | null | undefined): PollMinutes {
  const value = (raw ?? '').trim()
  const match = POLL_MINUTE_OPTIONS.find(m => String(m) === value)
  return match ?? DEFAULT_POLL_MINUTES
}

/** An i18n key of the `prInbox` relative-time labels and its params. */
export interface AgoLabel {
  key: 'prInbox.justNow' | 'prInbox.minsAgo' | 'prInbox.hoursAgo' | 'prInbox.daysAgo'
  params: Record<string, number>
}

/** How long ago `iso` was at `now` (epoch ms), for "Updated {time}". */
export function updatedAgo(iso: string, now: number): AgoLabel {
  const mins = Math.floor(Math.max(0, now - new Date(iso).getTime()) / 60_000)
  if (mins < 1) return { key: 'prInbox.justNow', params: {} }
  if (mins < 60) return { key: 'prInbox.minsAgo', params: { mins } }
  const hours = Math.floor(mins / 60)
  if (hours < 24) return { key: 'prInbox.hoursAgo', params: { hours } }
  return { key: 'prInbox.daysAgo', params: { days: Math.floor(hours / 24) } }
}
