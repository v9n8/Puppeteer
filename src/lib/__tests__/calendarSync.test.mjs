// Unit tests for lib/calendarSync.ts (Calendar load state, global error row,
// offline data kept, refresh tooltip) and the vi copy of calendar.json.
// Run: node --test src/lib/__tests__/calendarSync.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import {
  calendarBanner, calendarDisplayState, clockTime, keepStaleOnNetworkError, updatedLabel,
} from '../calendarSync.ts'

const base = { hasData: true, error: false, stale: false, accountCount: 2, accountErrorCount: 0, eventCount: 3 }
const state = (o) => calendarDisplayState({ ...base, ...o })

test('calendarDisplayState picks each of the five states', () => {
  assert.equal(state({ hasData: false, eventCount: 0 }), 'loading-first')
  assert.equal(state({ eventCount: 0 }), 'empty')
  assert.equal(state({}), 'ok')
  assert.equal(state({ error: true }), 'error-with-stale')
  assert.equal(state({ error: true, hasData: false, eventCount: 0 }), 'error-no-data')
})

test('calendarDisplayState treats every account failing as an error', () => {
  assert.equal(state({ accountErrorCount: 2, eventCount: 0 }), 'error-no-data')
  assert.equal(state({ accountErrorCount: 2 }), 'error-with-stale')
  // One account of two failing is a per-account row over the grid, never "no events".
  assert.equal(state({ accountErrorCount: 1, eventCount: 0 }), 'ok')
})

test('calendarDisplayState keeps stale data as stale even with no events', () => {
  assert.equal(state({ stale: true, eventCount: 0 }), 'error-with-stale')
  assert.equal(state({ stale: true }), 'error-with-stale')
})

const ev = (account_id, id) => ({ account_id, id })

test('keepStaleOnNetworkError: no previous data shows the result as is', () => {
  const res = { events: [ev('a', 1)], errors: [{ account_id: 'b', code: 'network' }] }
  assert.deepEqual(keepStaleOnNetworkError(null, res), { events: res.events, staleAt: null })
})

test('keepStaleOnNetworkError keeps the offline account and takes the others fresh', () => {
  const prev = { events: [ev('a', 'old-a'), ev('b', 'old-b')], errors: [], ts: 1000 }
  const res = { events: [ev('a', 'new-a')], errors: [{ account_id: 'b', code: 'network' }] }
  const out = keepStaleOnNetworkError(prev, res)
  assert.deepEqual(out.events, [ev('a', 'new-a'), ev('b', 'old-b')])
  assert.equal(out.staleAt, 1000)
})

test('keepStaleOnNetworkError keeps nothing for an account that had no data before', () => {
  // Opened offline, refreshed still offline: no calendar "as of" a load that never happened.
  const prev = { events: [ev('a', 'old-a')], errors: [{ account_id: 'b', code: 'network' }], ts: 1000 }
  const res = { events: [ev('a', 'new-a')], errors: [{ account_id: 'b', code: 'network' }] }
  assert.deepEqual(keepStaleOnNetworkError(prev, res), { events: res.events, staleAt: null })
  // An account that failed on auth before has nothing to keep either.
  const authPrev = { events: [], errors: [{ account_id: 'b', code: 'auth' }], ts: 1000 }
  assert.deepEqual(keepStaleOnNetworkError(authPrev, res), { events: res.events, staleAt: null })
})

test('keepStaleOnNetworkError does not keep data for a non-network error', () => {
  const prev = { events: [ev('b', 'old-b')], errors: [], ts: 1000 }
  const res = { events: [], errors: [{ account_id: 'b', code: 'auth' }] }
  assert.deepEqual(keepStaleOnNetworkError(prev, res), { events: [], staleAt: null })
  const ok = { events: [ev('b', 'new-b')], errors: [] }
  assert.deepEqual(keepStaleOnNetworkError(prev, ok), { events: ok.events, staleAt: null })
})

test('updatedLabel counts whole minutes since the last fetch', () => {
  const now = 10_000_000
  assert.deepEqual(updatedLabel(null, now), { key: 'refresh', n: 0 })
  assert.deepEqual(updatedLabel(now - 30_000, now), { key: 'updatedJustNow', n: 0 })
  assert.deepEqual(updatedLabel(now - 61_000, now), { key: 'updatedAgo', n: 1 })
  assert.deepEqual(updatedLabel(now - 59 * 60_000, now), { key: 'updatedAgo', n: 59 })
  // Clock moved back: never a negative count.
  assert.deepEqual(updatedLabel(now + 120_000, now), { key: 'updatedJustNow', n: 0 })
})

test('calendarBanner: Google off > feature off > failed > offline > none', () => {
  const b = (o) => calendarBanner({ error: null, featureIds: null, staleAt: null, ...o })
  assert.equal(b({ error: 'x', featureIds: ['productivity.calendar', 'integrations.google'], staleAt: 1 }), 'googleOff')
  assert.equal(b({ error: 'x', featureIds: ['productivity.calendar'] }), 'featureOff')
  assert.equal(b({ error: 'x', staleAt: 1 }), 'failed')
  assert.equal(b({ error: 'x', featureIds: [] }), 'failed')
  assert.equal(b({ staleAt: 1 }), 'offline')
  assert.equal(b({}), null)
})

test('clockTime pads hours and minutes', () => {
  assert.equal(clockTime(new Date(2026, 0, 2, 7, 5).getTime()), '07:05')
  assert.equal(clockTime(new Date(2026, 0, 2, 23, 59).getTime()), '23:59')
})

test('no vi calendar.json text says "event"', () => {
  const path = fileURLToPath(new URL('../../i18n/locales/vi/calendar.json', import.meta.url))
  const values = []
  const walk = (o) => {
    for (const v of Object.values(o)) {
      if (typeof v === 'string') values.push(v)
      else walk(v)
    }
  }
  walk(JSON.parse(readFileSync(path, 'utf8')))
  assert.deepEqual(values.filter(v => /\bevent\b/i.test(v)), [])
})
