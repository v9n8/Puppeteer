// Unit tests for lib/turnFailureRows.ts: a cut turn's failed result and its
// "Stopped mid-turn" mark found for each other, and the numbers the mark shows.
// Run: node --test src/lib/__tests__/turnFailureRows.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { failureRows, formatDuration, formatTokens, resultStatParts } from '../turnFailureRows.ts'

const user = (extra = {}) => ({ kind: 'user', text: 'go', ...extra })
const text = { kind: 'text', text: 'working' }
const cut = (reason = 'user') => ({ kind: 'turn_cut', reason, at: '2026-12-23T13:48:00Z' })
const failed = (extra = {}) => ({ kind: 'result', text: '[ede_diagnostic] result_type=user', is_error: true, ...extra })
const done = { kind: 'result', text: '', is_error: false }

const pairs = (rows) => ({ cutOf: [...rows.cutOf], statsOf: [...rows.statsOf.keys()] })

test('a mark written after the failed result pairs with it', () => {
  const entries = [user(), text, failed(), cut()]
  const rows = failureRows(entries)
  assert.deepEqual(pairs(rows), { cutOf: [[2, 'user']], statsOf: [3] })
  assert.equal(rows.statsOf.get(3), entries[2])
})

test('a mark written before the failed result pairs with it too', () => {
  const entries = [user(), text, cut('quota'), failed()]
  assert.deepEqual(pairs(failureRows(entries)), { cutOf: [[3, 'quota']], statsOf: [2] })
})

test('an old mark with no reason still pairs, with an empty reason', () => {
  assert.deepEqual(pairs(failureRows([user(), failed(), cut('')])), { cutOf: [[1, '']], statsOf: [2] })
})

test('a mark of another turn is not linked', () => {
  const entries = [user(), failed(), user(), text, cut()]
  assert.deepEqual(pairs(failureRows(entries)), { cutOf: [], statsOf: [] })
  assert.deepEqual(pairs(failureRows([user(), cut(), user(), failed()])), { cutOf: [], statsOf: [] })
})

test('a successful result keeps its own row', () => {
  assert.deepEqual(pairs(failureRows([user(), done, cut()])), { cutOf: [], statsOf: [] })
})

test('entries before the first prompt form a turn of their own', () => {
  assert.deepEqual(pairs(failureRows([failed(), cut(), user(), text])), { cutOf: [[0, 'user']], statsOf: [1] })
})

test('each turn pairs its own mark and result', () => {
  const entries = [user(), failed(), cut('user'), user(), cut('agent'), text, failed()]
  assert.deepEqual(pairs(failureRows(entries)), { cutOf: [[1, 'user'], [6, 'agent']], statsOf: [2, 4] })
})

test('a steer sent mid-turn does not split the turn', () => {
  const entries = [user(), text, user({ steer: true }), failed(), cut()]
  assert.deepEqual(pairs(failureRows(entries)), { cutOf: [[3, 'user']], statsOf: [4] })
})

test('key: the result and the mark change their memo key once paired', () => {
  const entries = [user(), text, failed()]
  const before = failureRows(entries)
  assert.deepEqual([0, 1, 2].map(before.key), ['', '', ''])
  entries.push(cut())
  const after = failureRows(entries)
  assert.deepEqual([0, 1, 2, 3].map(after.key), ['', '', 'cut:user', 'stats:2'])
})

const t = (key, p = {}) => {
  if (key === 'streamLog.turns') return `${p.count} lượt`
  if (key === 'streamLog.tokensSuffix') return `${p.tokens} tok`
  return key
}

test('resultStatParts: the header numbers, in the formats the result box prints', () => {
  const e = { duration_ms: 738_900, num_turns: 36, total_tokens: 5_900_000, cost_usd: 3.2112 }
  assert.deepEqual(resultStatParts(e, t), ['738.9s', '36 lượt', '5.90M tok', '$3.2112'])
  assert.deepEqual(resultStatParts({ ...e, cost_estimated: true }, t).at(-1), '~$3.2112')
})

test('resultStatParts: missing or zero numbers drop out', () => {
  assert.deepEqual(resultStatParts({}, t), [])
  assert.deepEqual(resultStatParts({ duration_ms: 0, num_turns: 0, total_tokens: 0, cost_usd: 0 }, t), [])
  assert.deepEqual(resultStatParts({ num_turns: 2, total_tokens: 1500 }, t), ['2 lượt', '1.5k tok'])
})

test('formatDuration / formatTokens keep their old output', () => {
  assert.deepEqual([undefined, 0, 450, 1000, 738_900].map(formatDuration), ['', '', '450ms', '1.0s', '738.9s'])
  assert.deepEqual([undefined, 0, 999, 1500, 2_500_000].map(formatTokens), ['0', '0', '999', '1.5k', '2.50M'])
})
