// Pure helpers for the Calendar screen's load state: which of loading / empty /
// error / ok to draw, which global error row to show, keeping the last data when
// the network drops, and the refresh button's "updated n minutes ago" label.
// Free of Vue / `@/` imports so `node --test` can load it.
import { mergeAccountEvents } from './calendarNow.ts'

export type CalendarDisplayState = 'loading-first' | 'empty' | 'error-with-stale' | 'error-no-data' | 'ok'

/** What the grid area shows for the range on screen. */
export function calendarDisplayState(s: {
  /** Data for the range on screen exists (fresh or stale). */
  hasData: boolean
  error: boolean
  stale: boolean
  accountCount: number
  accountErrorCount: number
  eventCount: number
}): CalendarDisplayState {
  const failed = s.error || s.stale || (s.accountCount > 0 && s.accountErrorCount >= s.accountCount)
  if (failed) return s.eventCount > 0 || s.stale ? 'error-with-stale' : 'error-no-data'
  if (!s.hasData) return 'loading-first'
  // A failed account may hold this range's events: show its row over the grid, not "no events".
  return s.eventCount === 0 && s.accountErrorCount === 0 ? 'empty' : 'ok'
}

type AccountErr = { account_id: string; code: string }

/**
 * Keep each account that failed with `network` at the events already on screen,
 * so going offline does not blank the grid. Only an account that loaded fine in
 * `prev` has data to keep. `staleAt` is the time of the kept data, or null when
 * nothing was kept.
 */
export function keepStaleOnNetworkError<E extends { account_id: string }>(
  prev: { events: E[]; errors: AccountErr[]; ts: number } | null,
  res: { events: E[]; errors: AccountErr[] },
): { events: E[]; staleAt: number | null } {
  if (!prev) return { events: res.events, staleAt: null }
  const failedBefore = new Set(prev.errors.map(e => e.account_id))
  const offline = res.errors.filter(e => e.code === 'network' && !failedBefore.has(e.account_id))
  if (!offline.length) return { events: res.events, staleAt: null }
  let events = res.events
  for (const e of offline) events = mergeAccountEvents(events, e.account_id, prev.events)
  return { events, staleAt: prev.ts }
}

/** i18n key (in `calendarSync`) + minutes for the refresh button's tooltip. */
export function updatedLabel(ts: number | null, now: number): { key: 'refresh' | 'updatedJustNow' | 'updatedAgo'; n: number } {
  if (ts === null) return { key: 'refresh', n: 0 }
  // A clock moved back gives a future ts: read it as "just now", never negative.
  const n = Math.max(0, Math.floor((now - ts) / 60_000))
  return { key: n === 0 ? 'updatedJustNow' : 'updatedAgo', n }
}

export type CalendarBannerKind = 'googleOff' | 'featureOff' | 'failed' | 'offline'

/** The one global row above the grid. A thrown error wins over the offline row. */
export function calendarBanner(s: { error: string | null; featureIds: string[] | null; staleAt: number | null }): CalendarBannerKind | null {
  if (s.error !== null) {
    if (s.featureIds?.includes('integrations.google')) return 'googleOff'
    if (s.featureIds?.length) return 'featureOff'
    return 'failed'
  }
  return s.staleAt !== null ? 'offline' : null
}

/** Local `HH:mm` of a timestamp. */
export function clockTime(ts: number): string {
  const d = new Date(ts)
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}
