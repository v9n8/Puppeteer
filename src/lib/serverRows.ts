// Pure helpers behind the Servers screen: sidebar filtering (search, tag,
// status) and grouping by first tag, the tag-chip editor's parsing, the SSH
// command for the ⋯ menu, the "Test all" summary, how fresh the last check is
// and the queue that tests a few servers at a time.
import { formatDate } from './dateFormat.ts'
import { groupRows, haystack, matchesSearch, splitTags, type RowGroup } from './listGroups.ts'

export type ServerStatus = 'online' | 'offline' | 'unknown'

/** The subset of the store's VpsServer these helpers read. */
export interface ServerLike {
  id: string
  label: string
  host: string
  port: number
  username: string
  tags: string | null
  status: 'online' | 'offline' | 'unknown' | null
  last_checked_at: string | null
}

export interface ServerFilters {
  search: string
  /** '' = every tag. */
  tag: string
}

/** A never-tested server (null status) counts as unknown. */
export function serverStatus(server: Pick<ServerLike, 'status'>): ServerStatus {
  return server.status === 'online' || server.status === 'offline' ? server.status : 'unknown'
}

export function matchesServer(server: ServerLike, filters: ServerFilters): boolean {
  const tags = splitTags(server.tags)
  if (filters.tag && !tags.includes(filters.tag)) return false
  const hay = haystack(server.label, server.host, server.username, ...tags)
  return matchesSearch(hay, filters.search)
}

export function filterServers<T extends ServerLike>(servers: readonly T[], filters: ServerFilters): T[] {
  return servers.filter((s) => matchesServer(s, filters))
}

/** Every tag in use, A–Z. */
export function allServerTags(servers: readonly ServerLike[]): string[] {
  const set = new Set<string>()
  for (const s of servers) for (const tag of splitTags(s.tags)) set.add(tag)
  return [...set].sort((a, b) => a.localeCompare(b))
}

/** Sidebar folders: by first tag, untagged last. */
export function groupServers<T extends ServerLike>(servers: readonly T[], untaggedLabel: string): RowGroup<T>[] {
  return groupRows(servers, (s) => splitTags(s.tags)[0] ?? null, (key) => key, untaggedLabel)
}

/** Adds the comma-separated tags typed in `input` to `tags` (trimmed, no duplicates). */
export function addTags(tags: readonly string[], input: string): string[] {
  const out = [...tags]
  for (const tag of splitTags(input)) if (!out.includes(tag)) out.push(tag)
  return out
}

/** Chips → the stored comma-separated string (none → null). */
export function joinTags(tags: readonly string[]): string | null {
  const clean = splitTags(tags.join(','))
  return clean.length > 0 ? clean.join(', ') : null
}

export function sshCommand(server: Pick<ServerLike, 'host' | 'port' | 'username'>): string {
  return `ssh -p ${server.port} ${server.username}@${server.host}`
}

/** Counts the results of a "Test all" run (a rejected test counts as offline). */
export function summarizeTests(results: ReadonlyArray<PromiseSettledResult<{ ok: boolean }>>): {
  online: number
  offline: number
} {
  let online = 0
  for (const r of results) if (r.status === 'fulfilled' && r.value.ok) online++
  return { online, offline: results.length - online }
}

export interface ServerDot {
  tone: 'online' | 'offline' | 'unknown' | 'testing' | 'stale'
  labelKey: string
  labelParams?: Record<string, string>
}

/**
 * The row's status dot: a running test wins over the last stored result (V3-52).
 * `staleAge` (the age text of a check over a day old) wins over the stored
 * result, even offline: a two-day-old outcome no longer says how the server is.
 */
export function serverDot(status: ServerStatus, testing: boolean, staleAge: string | null = null): ServerDot {
  if (testing) return { tone: 'testing', labelKey: 'servers.list.status.testing' }
  if (staleAge !== null) return { tone: 'stale', labelKey: 'servers.freshness.staleLabel', labelParams: { age: staleAge } }
  const labelKey = {
    online: 'servers.list.status.online',
    offline: 'servers.list.status.offline',
    unknown: 'servers.list.status.notChecked',
  }[status]
  return { tone: status, labelKey }
}

/** The sidebar legend: every stored state, then "Stale" (no age). */
export const LEGEND_DOTS: readonly ServerDot[] = [
  serverDot('online', false),
  serverDot('offline', false),
  serverDot('unknown', false),
  { tone: 'stale', labelKey: 'servers.freshness.stale' },
]

// ── Freshness ───────────────────────────────────────────────────────────────

/** Showing the screen re-tests a server whose last check is older than this. */
export const AUTO_TEST_AFTER_MS = 15 * 60_000
/** A check older than this shows as "Stale". */
export const STALE_AFTER_MS = 24 * 3_600_000
/** Most connection tests in flight at once, for the automatic test and "Test all". */
export const TEST_CONCURRENCY = 4
// A check stamped further ahead than this came from a skewed clock: test it again.
const FUTURE_SKEW_MS = 60_000

/** The last check as epoch ms; null when never checked or unreadable. */
function checkedAt(server: Pick<ServerLike, 'last_checked_at'>): number | null {
  if (!server.last_checked_at) return null
  const ms = Date.parse(server.last_checked_at)
  return Number.isNaN(ms) ? null : ms
}

export function serverFreshness(server: Pick<ServerLike, 'last_checked_at'>, now: number): 'fresh' | 'stale' | 'never' {
  const at = checkedAt(server)
  if (at === null) return 'never'
  return now - at > STALE_AFTER_MS ? 'stale' : 'fresh'
}

/** Never checked, checked over 15 minutes ago, or stamped in the future by a skewed clock. */
export function needsAutoTest(server: Pick<ServerLike, 'last_checked_at'>, now: number): boolean {
  const at = checkedAt(server)
  if (at === null) return true
  return now - at > AUTO_TEST_AFTER_MS || at - now > FUTURE_SKEW_MS
}

type Translate = (key: string, params?: Record<string, unknown>) => string

/**
 * How long ago the server was checked ("5 min ago", "vừa xong", a date past a
 * month), for every place that shows it; null when never checked or the stored
 * time is unreadable, so callers say "never checked" rather than show junk.
 */
export function serverCheckAge(server: Pick<ServerLike, 'last_checked_at'>, now: number, t: Translate): string | null {
  const at = checkedAt(server)
  if (at === null) return null
  const mins = Math.floor(Math.max(0, now - at) / 60_000)
  if (mins < 1) return t('servers.freshness.justNow')
  if (mins < 60) return t('servers.freshness.minsAgo', { n: mins })
  const hours = Math.floor(mins / 60)
  if (hours < 24) return t('servers.freshness.hoursAgo', { n: hours })
  const days = Math.floor(hours / 24)
  if (days < 30) return t('servers.freshness.daysAgo', { n: days })
  return formatDate(at)
}

/** The age text a stale dot shows (`serverDot`'s `staleAge`); null while the check is fresh or never ran. */
export function serverStaleAge(server: Pick<ServerLike, 'last_checked_at'>, now: number, t: Translate): string | null {
  return serverFreshness(server, now) === 'stale' ? serverCheckAge(server, now, t) : null
}

/** The fields a connection test writes to the server row. */
export interface TestedFields {
  status: 'online' | 'offline' | 'unknown' | null
  last_checked_at: string | null
  last_error_code: string | null
  last_error_detail: string | null
}

/** Where a test connects: an edit of any of these makes an earlier result about another target. */
export type ServerTarget = Pick<ServerLike, 'host' | 'port' | 'username'> & {
  auth_method: string
  private_key_path: string | null
}

/** Same rule as the backend's test write: a result only lands on a row that still points there. */
export function sameTarget(a: ServerTarget, b: ServerTarget): boolean {
  return (
    a.host === b.host &&
    a.port === b.port &&
    a.username === b.username &&
    a.auth_method === b.auth_method &&
    a.private_key_path === b.private_key_path
  )
}

/**
 * `server` as the backend stores it after a test that returned `result`
 * (a pass clears the reason), so a batch can update its rows without
 * reloading the whole list after every test.
 */
export function withTestResult<T extends TestedFields>(
  server: T,
  result: { ok: boolean; code: string | null; detail: string | null },
  checkedAt: string,
): T {
  return {
    ...server,
    status: result.ok ? 'online' : 'offline',
    last_checked_at: checkedAt,
    last_error_code: result.code,
    last_error_detail: result.detail,
  }
}

// ── Test queue ──────────────────────────────────────────────────────────────

/**
 * Runs `fn` over `items` with at most `limit` calls in flight. Settles like
 * `Promise.allSettled` (input order, never rejects): one failure never stops
 * the rest. A limit below 1 or not a number counts as 1.
 */
export async function runLimited<T, R>(
  items: readonly T[],
  limit: number,
  fn: (item: T) => Promise<R>,
): Promise<PromiseSettledResult<R>[]> {
  const out: PromiseSettledResult<R>[] = new Array(items.length)
  const slots = Number.isFinite(limit) ? Math.max(1, Math.floor(limit)) : 1
  let next = 0
  const worker = async () => {
    while (next < items.length) {
      const i = next++
      try {
        out[i] = { status: 'fulfilled', value: await fn(items[i]) }
      } catch (reason) {
        out[i] = { status: 'rejected', reason }
      }
    }
  }
  await Promise.all(Array.from({ length: Math.min(slots, items.length) }, worker))
  return out
}
