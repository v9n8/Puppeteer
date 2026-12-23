// Unit tests for lib/runArchive.ts (CA-08: archived sessions in History / Board).
// Run: node --test src/lib/__tests__/runArchive.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { applyArchived, archiveSideCounts, fallbackArchiveView, filterByArchive, isArchived } from '../runArchive.ts'

const runs = [
  { id: 'a' },
  { id: 'b', archived_at: '2026-11-27T10:00:00Z' },
  { id: 'c', archived_at: null },
  { id: 'cond', archived_at: 't1' },
  { id: 'w', archived_at: 't1', conductor_run_id: 'cond' },
]

test('History leaves archived sessions out by default', () => {
  assert.deepEqual(filterByArchive(runs, 'live').map((r) => r.id), ['a', 'c'])
})

test('the archived view lists only archived sessions, in the given order', () => {
  assert.deepEqual(filterByArchive(runs, 'archived').map((r) => r.id), ['b', 'cond', 'w'])
})

test('the count of each side leaves workers out, like the History rows', () => {
  assert.deepEqual(archiveSideCounts(runs), { live: 2, archived: 2 })
  assert.deepEqual(archiveSideCounts([]), { live: 0, archived: 0 })
})

test('a tab that lost its last session gives way to the other one, if it has some', () => {
  assert.equal(fallbackArchiveView('archived', { live: 3, archived: 0 }), 'live')
  assert.equal(fallbackArchiveView('live', { live: 0, archived: 2 }), 'archived')
  assert.equal(fallbackArchiveView('archived', { live: 3, archived: 1 }), 'archived')
  // Nothing on either side (a new project, or the list still loading): stay put.
  assert.equal(fallbackArchiveView('archived', { live: 0, archived: 0 }), 'archived')
})

test('isArchived reads a missing or null stamp as not archived', () => {
  assert.equal(isArchived({}), false)
  assert.equal(isArchived({ archived_at: null }), false)
  assert.equal(isArchived({ archived_at: 't' }), true)
})

test('applyArchived stamps or clears only the named records', () => {
  const list = runs.map((r) => ({ ...r }))
  applyArchived(list, ['a', 'w'], 't2')
  assert.deepEqual(list.map((r) => r.archived_at ?? null), ['t2', '2026-11-27T10:00:00Z', null, 't1', 't2'])
  applyArchived(list.values(), ['a', 'b'], null)
  assert.deepEqual(filterByArchive(list, 'archived').map((r) => r.id), ['cond', 'w'])
})
