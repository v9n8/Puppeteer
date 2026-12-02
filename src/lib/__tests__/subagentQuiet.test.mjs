// Unit tests for lib/subagentQuiet.ts (UX-113): a running sub-agent that has
// shown no change for a while reads "no news" instead of spinning on.
// Run: node --test src/lib/__tests__/subagentQuiet.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { QUIET_AFTER_MS, nextSeen, withQuiet } from '../subagentQuiet.ts'

const row = (key, extra = {}) => ({ key, type: 'Explore', description: key, state: 'running', background: true, steps: 0, ...extra })
const MIN = 60_000

test('a running row turns quiet once nothing about it changed for the threshold', () => {
  const rows = [row('a', { steps: 2, toolUses: 2, doing: { text: 'Bash', isSummary: false } })]
  let seen = nextSeen(new Map(), rows, 0)
  seen = nextSeen(seen, [{ ...rows[0] }], 3 * MIN)
  assert.equal(withQuiet(rows, seen, QUIET_AFTER_MS - 1)[0].state, 'running')
  const [r] = withQuiet(rows, seen, QUIET_AFTER_MS + 2 * MIN)
  assert.equal(r.state, 'stale')
  assert.equal(r.quietMs, QUIET_AFTER_MS + 2 * MIN)
  assert.deepEqual(r.doing, rows[0].doing, 'it still says what it was doing')
})

test('a new step, tool, token count or summary starts the wait again', () => {
  const base = row('a', { steps: 1, toolUses: 1, tokens: 100, doing: { text: 'Read', isSummary: false } })
  for (const change of [{ steps: 2 }, { toolUses: 2 }, { tokens: 200 }, { doing: { text: 'Fixing it', isSummary: true } }]) {
    const seen = nextSeen(nextSeen(new Map(), [base], 0), [{ ...base, ...change }], 6 * MIN)
    assert.equal(withQuiet([{ ...base, ...change }], seen, 7 * MIN)[0].state, 'running', JSON.stringify(change))
  }
})

test('only running rows are tracked, and a row gone is forgotten', () => {
  const seen = nextSeen(new Map(), [row('a'), row('b', { state: 'done' }), row('c', { state: 'stopped' })], 0)
  assert.deepEqual([...seen.keys()], ['a'])
  assert.deepEqual([...nextSeen(seen, [row('b', { state: 'done' })], MIN).keys()], [])
  const done = row('b', { state: 'done' })
  assert.equal(withQuiet([done], seen, 99 * MIN)[0], done, 'a finished row is left as it is')
})

test('a row the map has not seen yet is not quiet', () => {
  const r = row('new')
  assert.equal(withQuiet([r], new Map(), 99 * MIN)[0], r)
})

test('a row that changed since the map last saw it is not quiet, even before the map catches up', () => {
  const seen = nextSeen(new Map(), [row('a', { steps: 1 })], 0)
  assert.equal(withQuiet([row('a', { steps: 2 })], seen, 99 * MIN)[0].state, 'running')
})
