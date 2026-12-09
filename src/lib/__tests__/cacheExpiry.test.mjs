// Unit tests for lib/cacheExpiry.ts (TR-07: the /compact suggestion once the
// prompt cache has expired) and the TTL the context meter carries.
// Run: node --test src/lib/__tests__/cacheExpiry.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { register } from 'node:module'

register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const {
  CACHE_CHIP_MIN_CONTEXT, cacheTtlMs, cacheState, pickCacheTtl, shouldShowCacheChip,
  dismissCacheChip, cacheChipDismissedAt, cacheAnchorAt,
} = await import('../cacheExpiry.ts')
const { parseStreamLogWindow, applyContextUsage } = await import('../streamEvents.ts')

const HOUR = 3_600_000
const MIN5 = 300_000
const T = '2026-12-10T12:00:00Z'
const at = (ms) => Date.parse(T) + ms
const u1h = { input_tokens: 5, cache_creation_input_tokens: 900, cache_creation: { ephemeral_1h_input_tokens: 900, ephemeral_5m_input_tokens: 0 } }
const u5m = { input_tokens: 5, cache_creation_input_tokens: 900, cache_creation: { ephemeral_1h_input_tokens: 0, ephemeral_5m_input_tokens: 900 } }
const uNone = { input_tokens: 5, cache_creation_input_tokens: 900 }

test('the TTL comes from the 1 h / 5 min split, else it is unknown', () => {
  assert.equal(cacheTtlMs(u1h), HOUR)
  assert.equal(cacheTtlMs(u5m), MIN5)
  assert.equal(cacheTtlMs(uNone), null)
  assert.equal(cacheTtlMs({ cache_creation: { ephemeral_1h_input_tokens: 0, ephemeral_5m_input_tokens: 0 } }), null)
  assert.equal(cacheTtlMs(undefined), null)
})

test('cacheState: 1 h valid / 1 h expired / 5 min / unknown', () => {
  assert.deepEqual(cacheState(HOUR, T, at(59 * 60_000)), { ttlMs: HOUR, expiresAt: at(HOUR), expired: false })
  assert.deepEqual(cacheState(HOUR, T, at(61 * 60_000)), { ttlMs: HOUR, expiresAt: at(HOUR), expired: true })
  assert.equal(cacheState(MIN5, T, at(4 * 60_000)).expired, false)
  assert.equal(cacheState(MIN5, T, at(6 * 60_000)).expired, true)
  assert.deepEqual(cacheState(null, T, at(10 * HOUR)), { ttlMs: null, expiresAt: null, expired: false })
})

test('no last-request time is never expired', () => {
  assert.equal(cacheState(HOUR, null, at(10 * HOUR)).expired, false)
  assert.equal(cacheState(HOUR, 'not a date', at(10 * HOUR)).expired, false)
})

const expired = cacheState(HOUR, T, at(2 * HOUR))
const base = { engine: 'claude', running: false, contextTokens: 250_000, contextStale: false, state: expired, dismissedTurn: null, turnMarker: T }

test('the chip shows for a large, idle, expired Claude session only', () => {
  assert.equal(CACHE_CHIP_MIN_CONTEXT, 200_000)
  assert.equal(shouldShowCacheChip(base), true)
  assert.equal(shouldShowCacheChip({ ...base, contextTokens: 150_000 }), false)
  assert.equal(shouldShowCacheChip({ ...base, engine: 'codex' }), false)
  assert.equal(shouldShowCacheChip({ ...base, running: true }), false)
  assert.equal(shouldShowCacheChip({ ...base, state: cacheState(HOUR, T, at(30 * 60_000)) }), false)
})

test('an unknown TTL or no time shows no chip', () => {
  assert.equal(shouldShowCacheChip({ ...base, state: cacheState(null, T, at(2 * HOUR)) }), false)
  assert.equal(shouldShowCacheChip({ ...base, state: cacheState(HOUR, null, at(2 * HOUR)) }), false)
})

test('a dismissal holds for its turn and ends with the next one', () => {
  dismissCacheChip('run-1', T)
  // Read back as on a return to the session (switching away keeps the Map).
  const dismissedTurn = cacheChipDismissedAt('run-1')
  assert.equal(dismissedTurn, T)
  assert.equal(shouldShowCacheChip({ ...base, dismissedTurn }), false)
  const next = '2026-12-10T15:00:00Z'
  assert.equal(shouldShowCacheChip({ ...base, dismissedTurn, turnMarker: next, state: cacheState(HOUR, next, Date.parse(next) + 2 * HOUR) }), true)
  assert.equal(cacheChipDismissedAt('run-2'), null)
})

test('the live TTL wins, the log one fills in', () => {
  assert.equal(pickCacheTtl({ cacheTtlMs: MIN5 }, HOUR), MIN5)
  assert.equal(pickCacheTtl({ cacheTtlMs: null }, HOUR), HOUR)
  assert.equal(pickCacheTtl(undefined, HOUR), HOUR)
  assert.equal(pickCacheTtl(undefined, null), null)
})

const asst = (usage, parent = null) => ({ type: 'assistant', parent_tool_use_id: parent, message: { role: 'assistant', content: [], usage } })

test('the meter takes the TTL from the main thread only', () => {
  const m = { contextTokens: 0, contextStale: false, sawAssistantUsage: false, cacheTtlMs: null }
  applyContextUsage(m, asst(u5m))
  assert.equal(m.cacheTtlMs, MIN5)
  // A sub-agent's usage is its own window and its own cache.
  applyContextUsage(m, asst(u1h, 'toolu_task'))
  assert.equal(m.cacheTtlMs, MIN5)
  // A usage without the split (a pure cache read) keeps the known TTL.
  applyContextUsage(m, asst(uNone))
  assert.equal(m.cacheTtlMs, MIN5)
  const fresh = { contextTokens: 0, contextStale: false, sawAssistantUsage: false }
  applyContextUsage(fresh, asst(u1h, 'toolu_task'))
  assert.equal(fresh.cacheTtlMs, undefined)
})

test('a saved log yields the TTL of its latest main-thread usage', () => {
  const s = parseStreamLogWindow([JSON.stringify(asst(u5m)), JSON.stringify(asst(u1h)), JSON.stringify(asst(u5m, 'toolu_x'))])
  assert.equal(s.cacheTtlMs, HOUR)
  assert.equal(parseStreamLogWindow([JSON.stringify(asst(uNone))]).cacheTtlMs, null)
})

test('the chip sends /compact only from its click, through sendSlashCommand', () => {
  const src = readFileSync(new URL('../../components/sessions/CacheExpiryChip.vue', import.meta.url), 'utf8')
  const calls = src.match(/sendSlashCommand\(/g) ?? []
  assert.equal(calls.length, 1)
  assert.match(src, /function compact\(\) \{\s*sendSlashCommand\('\/compact'\)\s*\}/)
  assert.match(src, /@click="compact"/)
  assert.doesNotMatch(src, /watch\([^)]*compact/)
})

test('a context figure from before a compaction shows no chip', () => {
  // An older CLI's compact_boundary without post_tokens keeps the old, larger figure.
  assert.equal(shouldShowCacheChip({ ...base, contextStale: true }), false)
})

test('the cache runs from the last main-thread request when the live session saw it', () => {
  const live = { contextTokens: 0, contextStale: false, sawAssistantUsage: false }
  applyContextUsage(live, { type: 'assistant', parent_tool_use_id: null, message: { usage: u1h } }, at(0))
  // A subagent's request is not the session's.
  applyContextUsage(live, { type: 'assistant', parent_tool_use_id: 'toolu_1', message: { usage: u1h } }, at(HOUR))
  assert.equal(live.lastRequestAt, at(0))
  // The turn ended (e.g. a local /cost) 50 minutes later: the anchor stays.
  const turnEnd = new Date(at(50 * 60_000)).toISOString()
  assert.equal(cacheAnchorAt(live.lastRequestAt, turnEnd), T.replace('Z', '.000Z'))
  assert.equal(cacheState(HOUR, cacheAnchorAt(live.lastRequestAt, turnEnd), at(HOUR + 1)).expired, true)
  // Nothing live (a past session, an app restart): the turn's end, as before.
  assert.equal(cacheAnchorAt(null, turnEnd), turnEnd)
  assert.equal(cacheAnchorAt(undefined, null), null)
  // A log replay passes no clock and sets no anchor.
  const replay = { contextTokens: 0, contextStale: false, sawAssistantUsage: false }
  applyContextUsage(replay, { type: 'assistant', parent_tool_use_id: null, message: { usage: u1h } })
  assert.equal(replay.lastRequestAt, undefined)
})

test('the chip wires the stale flag, the live anchor and a tap-reachable explanation', () => {
  const src = readFileSync(new URL('../../components/sessions/CacheExpiryChip.vue', import.meta.url), 'utf8')
  assert.match(src, /contextStale: contextStale\.value,/)
  assert.match(src, /cacheAnchorAt\(session\.value\?\.lastRequestAt, turnEndAt\.value\)/)
  assert.match(src, /turnMarker: turnEndAt\.value,/)
  assert.match(src, /<InfoTip :text="t\('cacheExpiry\.body', \{ tokens \}\)" \/>/)
  const live = readFileSync(new URL('../../stores/liveRuns.ts', import.meta.url), 'utf8')
  assert.match(live, /applyContextUsage\(s, payload, Date\.now\(\)\)/)
})
