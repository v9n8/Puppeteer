// Unit tests for lib/tabDiscard.ts (which file tabs hold edits a close would drop).
// Run: node --test src/lib/__tests__/tabDiscard.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { dirtyKey, dirtyAmong, dirtyOfRuns, tabsClosedByOthers } from '../tabDiscard.ts'
import { emptyState, openTab, togglePin } from '../sessionTabs.ts'

const A = 'file:a.ts'
const B = 'file:b.ts'

test('dirtyAmong: a dirty tab needs a confirm, a clean one does not', () => {
  const dirty = new Set([dirtyKey('r1', A)])
  assert.deepEqual(dirtyAmong('r1', [A], dirty), [A])
  assert.deepEqual(dirtyAmong('r1', [B], dirty), [])
  assert.deepEqual(dirtyAmong('r1', [], dirty), [])
})

test('dirtyAmong: edits of another Session do not count', () => {
  assert.deepEqual(dirtyAmong('r2', [A], new Set([dirtyKey('r1', A)])), [])
})

test('tabsClosedByOthers: everything but the kept tab and the pinned ones', () => {
  let s = emptyState()
  for (const p of ['a.ts', 'b.ts', 'c.ts', 'd.ts']) s = openTab(s, p, null)
  s = togglePin(s, 'file:d.ts')
  assert.deepEqual(tabsClosedByOthers(s, 'file:a.ts'), ['file:b.ts', 'file:c.ts'])
})

test('close others with one dirty tab among them asks once, for that tab only', () => {
  let s = emptyState()
  for (const p of ['a.ts', 'b.ts', 'c.ts']) s = openTab(s, p, null)
  const dirty = new Set([dirtyKey('r1', 'file:c.ts')])
  assert.deepEqual(dirtyAmong('r1', tabsClosedByOthers(s, 'file:a.ts'), dirty), ['file:c.ts'])
  // The kept tab's own edits are not at risk.
  assert.deepEqual(dirtyAmong('r1', tabsClosedByOthers(s, 'file:c.ts'), dirty), [])
})

test('dirtyOfRuns: closing a project tab asks for the unsaved tabs of its own Sessions only', () => {
  const dirty = new Set([dirtyKey('r1', A), dirtyKey('r2', B), dirtyKey('r1', 'file:x|y.ts')])
  const ofProject = (runId) => runId === 'r1'
  assert.deepEqual(dirtyOfRuns(dirty, ofProject), [A, 'file:x|y.ts'])
  assert.deepEqual(dirtyOfRuns(dirty, () => false), [])
  assert.deepEqual(dirtyOfRuns(new Set(), ofProject), [])
})
