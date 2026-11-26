// Unit tests for lib/runSelection.ts (CA-25: several History rows at once).
// Run: node --test src/lib/__tests__/runSelection.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  EMPTY_SELECTION, clickIntent, keepListed, planBulk, selectRange, toggleRun,
} from '../runSelection.ts'

const order = ['a', 'b', 'c', 'd', 'e']
const ids = (sel) => [...sel.ids].sort()

test('clickIntent: ⌘ on macOS, Ctrl elsewhere toggles; Shift ranges; a plain click opens', () => {
  const keys = (k) => ({ metaKey: false, ctrlKey: false, shiftKey: false, ...k })
  assert.equal(clickIntent(keys({ metaKey: true }), true), 'toggle')
  assert.equal(clickIntent(keys({ ctrlKey: true }), true), null)
  assert.equal(clickIntent(keys({ ctrlKey: true }), false), 'toggle')
  assert.equal(clickIntent(keys({ metaKey: true }), false), null)
  assert.equal(clickIntent(keys({ shiftKey: true }), true), 'range')
  assert.equal(clickIntent(keys({}), true), null)
})

test('toggle adds a row, a second toggle takes it out; the row anchors', () => {
  let sel = toggleRun(EMPTY_SELECTION, 'b')
  sel = toggleRun(sel, 'd')
  assert.deepEqual(ids(sel), ['b', 'd'])
  assert.equal(sel.anchor, 'd')
  sel = toggleRun(sel, 'b')
  assert.deepEqual(ids(sel), ['d'])
  assert.equal(sel.anchor, 'b')
  assert.equal(EMPTY_SELECTION.ids.size, 0, 'the empty selection is never changed')
})

test('a range follows the given order, both ways, and keeps what was picked', () => {
  const down = selectRange(toggleRun(EMPTY_SELECTION, 'b'), 'd', order)
  assert.deepEqual(ids(down), ['b', 'c', 'd'])
  assert.equal(down.anchor, 'b')
  const up = selectRange(toggleRun(EMPTY_SELECTION, 'd'), 'a', order)
  assert.deepEqual(ids(up), ['a', 'b', 'c', 'd'])
  const plus = selectRange(toggleRun(toggleRun(EMPTY_SELECTION, 'e'), 'a'), 'b', order)
  assert.deepEqual(ids(plus), ['a', 'b', 'e'])
})

test('a range spans pages: the order is the whole list, not one page', () => {
  const all = Array.from({ length: 120 }, (_, i) => `r${i}`)
  const sel = selectRange(toggleRun(EMPTY_SELECTION, 'r10'), 'r109', all)
  assert.equal(sel.ids.size, 100)
})

test('a range without an anchor (or a gone one) picks the row and anchors it', () => {
  const sel = selectRange(EMPTY_SELECTION, 'c', order)
  assert.deepEqual(ids(sel), ['c'])
  assert.equal(sel.anchor, 'c')
  const stale = selectRange({ ids: new Set(), anchor: 'gone' }, 'b', order)
  assert.deepEqual(ids(stale), ['b'])
  assert.equal(selectRange(EMPTY_SELECTION, 'unknown', order), EMPTY_SELECTION)
})

test('clear: keepListed drops rows that left the list, and the anchor with them', () => {
  const sel = { ids: new Set(['a', 'c', 'x']), anchor: 'x' }
  const kept = keepListed(sel, order)
  assert.deepEqual(ids(kept), ['a', 'c'])
  assert.equal(kept.anchor, null)
  assert.equal(keepListed(kept, order), kept, 'unchanged: same object')
  assert.equal(keepListed(kept, []).ids.size, 0)
})

test('planBulk skips running rows for archive and trash, protected ones for trash only', () => {
  const runs = [
    { id: 'a' },
    { id: 'run', running: true },
    { id: 'safe', protected: true },
    { id: 'both', protected: true, running: true },
  ]
  const isRunning = (r) => !!r.running
  const archive = planBulk(runs, 'archive', isRunning)
  assert.deepEqual(archive.targets.map((r) => r.id), ['a', 'safe'])
  assert.deepEqual([archive.running, archive.protected], [2, 0])
  const trash = planBulk(runs, 'trash', isRunning)
  assert.deepEqual(trash.targets.map((r) => r.id), ['a'])
  assert.deepEqual([trash.running, trash.protected], [2, 1])
  assert.equal(planBulk(runs, 'flag', isRunning).targets.length, 4)
  assert.equal(planBulk(runs, 'unarchive', isRunning).targets.length, 4)
})
