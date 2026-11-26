// Unit tests for lib/runArchive.ts (CA-08: archived sessions in History / Board).
// Run: node --test src/lib/__tests__/runArchive.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { applyArchived, archivedCount, filterByArchive, isArchived } from '../runArchive.ts'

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

test('the archived count leaves workers out, like the History rows', () => {
  assert.equal(archivedCount(runs), 2)
  assert.equal(archivedCount([]), 0)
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
