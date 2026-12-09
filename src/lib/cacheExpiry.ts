// TR-07: the prompt cache's expiry, and when the composer suggests `/compact`.
// Kept free of Vue / DOM / `@/` imports so it can be unit-tested with
// `node --test`.
//
// Honest about the gain: once the cache has expired, `/compact` itself reads
// the whole context again without the cache, so it cannot avoid that cost. It
// only makes the turns after it lighter. The chip is a suggestion and nothing
// here ever sends `/compact` by itself.

/**
 * Smallest context (tokens) worth the suggestion. Twin of `CONTEXT_MIN` in
 * `src-tauri/src/runs/precompact.rs`: change both together.
 */
export const CACHE_CHIP_MIN_CONTEXT = 200_000

const ONE_HOUR_MS = 3_600_000
const FIVE_MIN_MS = 300_000

/**
 * The cache TTL an Anthropic `usage` blob wrote with: 1 h when
 * `cache_creation.ephemeral_1h_input_tokens > 0`, else 5 min when the 5 min
 * split is, else null (no split reported: unknown).
 */
export function cacheTtlMs(usage: unknown): number | null {
  if (!usage || typeof usage !== 'object') return null
  const split = (usage as Record<string, unknown>).cache_creation
  if (!split || typeof split !== 'object') return null
  const tok = (k: string) => {
    const v = (split as Record<string, unknown>)[k]
    return typeof v === 'number' ? v : 0
  }
  if (tok('ephemeral_1h_input_tokens') > 0) return ONE_HOUR_MS
  if (tok('ephemeral_5m_input_tokens') > 0) return FIVE_MIN_MS
  return null
}

export interface CacheState {
  ttlMs: number | null
  /** Epoch ms when the cache expires; null when the TTL or the time is unknown. */
  expiresAt: number | null
  expired: boolean
}

/**
 * Whether the cache written by the last request has expired at `now`. An
 * unknown TTL or last-request time is never "expired": no guess, no chip.
 */
export function cacheState(
  ttlMs: number | null | undefined,
  lastRequestAt: string | null | undefined,
  now: number,
): CacheState {
  const at = lastRequestAt ? Date.parse(lastRequestAt) : NaN
  if (!ttlMs || !Number.isFinite(at)) return { ttlMs: null, expiresAt: null, expired: false }
  const expiresAt = at + ttlMs
  return { ttlMs, expiresAt, expired: now >= expiresAt }
}

/**
 * What the cache's TTL runs from (ISO): the live session's last main-thread
 * request when it saw one, else the turn's end (a past session, an app
 * restart). A turn without a request (a local `/cost`) keeps the first.
 */
export function cacheAnchorAt(liveRequestMs: number | null | undefined, turnEnd: string | null): string | null {
  return liveRequestMs ? new Date(liveRequestMs).toISOString() : turnEnd
}

/** The live session's TTL when it measured one, else the one read from the log. */
export function pickCacheTtl(
  live: { cacheTtlMs?: number | null } | undefined,
  history: number | null,
): number | null {
  return live?.cacheTtlMs ?? history ?? null
}

export interface CacheChipInput {
  engine: string | null | undefined
  /** A turn is in progress (or a message is being sent). */
  running: boolean
  contextTokens: number
  /** The figure predates the last `/compact` (no `post_tokens`): no chip on it. */
  contextStale: boolean
  state: CacheState
  /** The turn marker the chip was dismissed at, if any. */
  dismissedTurn: string | null
  /** Identifies the last turn: a new turn gives a new marker. */
  turnMarker: string | null
}

export function shouldShowCacheChip(i: CacheChipInput): boolean {
  if (i.engine !== 'claude' || i.running) return false
  if (i.contextStale || i.contextTokens < CACHE_CHIP_MIN_CONTEXT || !i.state.expired) return false
  return i.dismissedTurn === null || i.dismissedTurn !== i.turnMarker
}

// Dismissals live in memory only: they survive switching sessions, not a
// restart. One entry per run, the marker of the turn it was dismissed at.
const dismissed = new Map<string, string>()

export function dismissCacheChip(runId: string, turnMarker: string): void {
  dismissed.set(runId, turnMarker)
}

/** The turn marker the run's chip was dismissed at, or null. */
export function cacheChipDismissedAt(runId: string): string | null {
  return dismissed.get(runId) ?? null
}
