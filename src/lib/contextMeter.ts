// The context meter: how full the context window is, read from stream
// events. Kept free of Vue / DOM / `@/` imports so it can be unit-tested with
// `node --test`.
import { cacheTtlMs } from './cacheExpiry'

/** Sum every input-side token (incl. cache) plus output for one `usage` blob. */
function sumUsage(usage: Record<string, unknown> | undefined): number | null {
  if (!usage || typeof usage !== 'object') return null
  const tok = (k: string) => (typeof usage[k] === 'number' ? (usage[k] as number) : 0)
  const total =
    tok('input_tokens') +
    tok('output_tokens') +
    tok('cache_creation_input_tokens') +
    tok('cache_read_input_tokens')
  return total > 0 ? total : null
}

/**
 * Tokens occupying the context window after a single `assistant` message — its
 * per-API-call `usage` (uncached input + cache read/creation + output). This is
 * the true window occupancy at that point in the turn: the whole prior history
 * rides in as `cache_read_input_tokens`, so the figure grows turn over turn.
 *
 * Deliberately ignores `result` events: in an agentic turn the SDK makes many
 * model calls and the `result` usage is their *cumulative sum*, which massively
 * over-counts the window (and swings with how many tool calls ran). Use
 * `extractTurnTotalTokens` for that cumulative figure instead.
 */
export function extractContextTokens(evt: unknown): number | null {
  if (!evt || typeof evt !== 'object') return null
  const e = evt as Record<string, unknown>
  if (e.type !== 'assistant') return null
  // A subagent's message (RT-09): its own, smaller window, not the session's.
  if (e.parent_tool_use_id != null) return null
  const message = e.message as Record<string, unknown> | undefined
  return sumUsage(message?.usage as Record<string, unknown> | undefined)
}

/**
 * Cumulative token usage for a whole turn, read from the `result` event. Sums
 * across every model call the turn made, so it is *not* a context-window size —
 * use it only as a last-resort occupancy estimate for engines that never emit
 * per-message `assistant` usage.
 */
export function extractTurnTotalTokens(evt: unknown): number | null {
  if (!evt || typeof evt !== 'object') return null
  const e = evt as Record<string, unknown>
  if (e.type !== 'result') return null
  return sumUsage(e.usage as Record<string, unknown> | undefined)
}

/** True when the event is a compaction boundary (context was just shrunk). */
export function isCompactBoundary(evt: unknown): boolean {
  if (!evt || typeof evt !== 'object') return false
  const e = evt as Record<string, unknown>
  return e.type === 'system' && e.subtype === 'compact_boundary'
}

/** The context meter's fields, on a live session or a parsed log window. */
export interface ContextMeter {
  contextTokens: number
  /**
   * The figure predates the last `/compact` (RT-09): the window was shrunk but
   * no reply has measured it again. The meter stays, marked as re-measuring.
   */
  contextStale: boolean
  /** True once a per-message `assistant` usage has set `contextTokens`. */
  sawAssistantUsage: boolean
  /**
   * TR-07: the prompt cache's TTL, from the same main-thread `assistant` usage.
   * A usage without the 1 h / 5 min split keeps the last known TTL: a cache
   * read refreshes the TTL of the prefix it read.
   */
  cacheTtlMs?: number | null
  /**
   * TR-07: when (epoch ms) the last main-thread request answered, set only by
   * a live feed (`now` given): the cache's TTL runs from it. A log replay has
   * no clock and leaves it unset.
   */
  lastRequestAt?: number | null
}

/**
 * Feeds one event to the context meter: the LATEST per-message `assistant`
 * usage is the window size, the cumulative `result` total only a fallback for
 * engines without per-message usage. A compaction keeps a figure (the
 * boundary's `post_tokens` when given, else the one before) marked stale until
 * the next usage, instead of 0 — which hid the meter (RT-09).
 */
export function applyContextUsage(m: ContextMeter, evt: unknown, now?: number): void {
  if (isCompactBoundary(evt)) {
    const meta = (evt as Record<string, unknown>).compact_metadata as Record<string, unknown> | undefined
    const post = Number(meta?.post_tokens)
    if (Number.isFinite(post) && post > 0) m.contextTokens = post
    m.contextStale = true
    m.sawAssistantUsage = false
    return
  }
  const ctx = extractContextTokens(evt)
  if (ctx !== null) {
    m.contextTokens = ctx
    m.contextStale = false
    m.sawAssistantUsage = true
    const ttl = cacheTtlMs(((evt as Record<string, unknown>).message as Record<string, unknown>).usage)
    if (ttl !== null) m.cacheTtlMs = ttl
    if (now !== undefined) m.lastRequestAt = now
  } else if (!m.sawAssistantUsage) {
    const total = extractTurnTotalTokens(evt)
    if (total !== null) {
      m.contextTokens = total
      m.contextStale = false
    }
  }
}
