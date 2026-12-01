// Unit tests for lib/runOrder.ts (History order: background refreshes keep the
// rows still, a run that starts moves to the top) plus static checks that every
// start path moves the row. The repo has no store-mount tests.
// Run: node --test src/lib/__tests__/runOrder.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { compareRuns, mergeKeepingOrder, touchRunOrder } from '../runOrder.ts'

const row = (id, at, extra = {}) => ({ id, pinned: false, created_at: at, last_activity_at: at, ...extra })
const ids = (list) => list.map(r => r.id)

test('compareRuns: pinned first, then the latest activity', () => {
  const list = [row('old', '2026-11-01T00:00:00Z'), row('new', '2026-11-30T00:00:00Z'), row('pin', '2026-10-01T00:00:00Z', { pinned: true })]
  assert.deepEqual(ids(list.sort(compareRuns)), ['pin', 'new', 'old'])
})

test('a never-started session low in the list moves to the top when it starts', () => {
  const runs = [row('a', '2026-11-30T00:00:00Z'), row('b', '2026-11-29T00:00:00Z'), row('draft', '2026-11-01T00:00:00Z')]
  const meta = new Map([['draft', { ...runs[2] }]])
  touchRunOrder(runs, meta, 'draft', '2026-12-01T00:00:00Z')
  assert.deepEqual(ids(runs), ['draft', 'a', 'b'])
  assert.equal(runs[0].last_activity_at, '2026-12-01T00:00:00Z')
  assert.equal(meta.get('draft').last_activity_at, '2026-12-01T00:00:00Z')
})

test('a started session stays below pinned rows', () => {
  const runs = [row('pin', '2026-10-01T00:00:00Z', { pinned: true }), row('a', '2026-11-30T00:00:00Z'), row('draft', '2026-11-01T00:00:00Z')]
  touchRunOrder(runs, new Map(), 'draft', '2026-12-01T00:00:00Z')
  assert.deepEqual(ids(runs), ['pin', 'draft', 'a'])
})

test('a started session moves alone: rows a refresh left in place keep their order', () => {
  const current = [row('a', '2026-11-30T00:00:00Z'), row('b', '2026-11-29T00:00:00Z'), row('c', '2026-11-28T00:00:00Z'), row('draft', '2026-11-01T00:00:00Z')]
  // The refresh brought newer activity for c and b, but kept the rows where they were.
  const fresh = [row('c', '2026-11-30T12:00:00Z'), row('b', '2026-11-30T06:00:00Z'), row('a', '2026-11-30T00:00:00Z'), row('draft', '2026-11-01T00:00:00Z')]
  const runs = mergeKeepingOrder(current, fresh)
  touchRunOrder(runs, new Map(), 'draft', '2026-12-01T00:00:00Z')
  assert.deepEqual(ids(runs), ['draft', 'a', 'b', 'c'])
})

test('touching a run that is not in the list leaves the list alone', () => {
  const runs = [row('a', '2026-11-30T00:00:00Z'), row('b', '2026-11-29T00:00:00Z')]
  touchRunOrder(runs, new Map(), 'other', '2026-12-01T00:00:00Z')
  assert.deepEqual(ids(runs), ['a', 'b'])
})

test('a background refresh keeps the on-screen order even when activity changed', () => {
  const current = [row('a', '2026-11-30T00:00:00Z'), row('b', '2026-11-29T00:00:00Z'), row('c', '2026-11-28T00:00:00Z')]
  // The backend says c is now the latest (e.g. a worker wrote to it): the row must not jump.
  const fresh = [row('c', '2026-12-01T00:00:00Z'), row('a', '2026-11-30T00:00:00Z'), row('b', '2026-11-29T00:00:00Z')]
  const merged = mergeKeepingOrder(current, fresh)
  assert.deepEqual(ids(merged), ['a', 'b', 'c'])
  assert.equal(merged[2].last_activity_at, '2026-12-01T00:00:00Z')
})

test('a started session stays on top through the refresh that follows the start', () => {
  const runs = [row('a', '2026-11-30T00:00:00Z'), row('b', '2026-11-29T00:00:00Z'), row('draft', '2026-11-01T00:00:00Z')]
  touchRunOrder(runs, new Map(), 'draft', '2026-12-01T00:00:00Z')
  const fresh = [row('draft', '2026-12-01T00:00:01Z'), row('a', '2026-11-30T00:00:00Z'), row('b', '2026-11-29T00:00:00Z')]
  assert.deepEqual(ids(mergeKeepingOrder(runs, fresh)), ['draft', 'a', 'b'])
})

test('a refresh slots a new row at its sorted place and drops a deleted one', () => {
  const current = [row('a', '2026-11-30T00:00:00Z'), row('b', '2026-11-28T00:00:00Z'), row('gone', '2026-11-27T00:00:00Z')]
  const fresh = [row('a', '2026-11-30T00:00:00Z'), row('new', '2026-11-29T00:00:00Z'), row('b', '2026-11-28T00:00:00Z')]
  assert.deepEqual(ids(mergeKeepingOrder(current, fresh)), ['a', 'new', 'b'])
})

const src = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')

test('starting a conductor (first send, handoff) moves its row to the top', () => {
  const body = src('../../stores/conductor.ts').match(/async function start\([\s\S]*?\n {2}\}\n/)
  assert.ok(body, 'conductor start() not found')
  const call = body[0].indexOf("invoke<ConductorStarted>('start_conductor'")
  const touch = body[0].indexOf('.touchRun(runId)')
  assert.ok(call >= 0 && touch > call, 'start() must touch the run after start_conductor succeeds')
})

test('a run announced live from any window (pop-out, remote) moves its row to the top', () => {
  const handler = src('../../composables/useMainWindowEvents.ts').match(/'run:activated',([\s\S]*?)\n {6}\)\n/)
  assert.ok(handler, 'run:activated handler not found')
  assert.ok(handler[1].includes('runsStore.touchRun(run_id)'), 'the run:activated handler must touch the run')
})
