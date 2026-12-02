// Unit tests for lib/runKeep.ts: what "Clear all sessions" keeps in the list.
// Run: node --test src/lib/__tests__/runKeep.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { keptByClearAll } from '../runKeep.ts'

const ids = (runs) => keptByClearAll(runs).map((r) => r.id)

test('keeps running, pinned, protected and archived runs, drops plain ones', () => {
  const runs = [
    { id: 'plain', status: 'done' },
    { id: 'running', status: 'running' },
    { id: 'pinned', status: 'done', pinned: true },
    { id: 'protected', status: 'error', protected: true },
    { id: 'archived', status: 'done', archived_at: '2026-11-01T00:00:00Z' },
    { id: 'unarchived', status: 'done', archived_at: null, pinned: false, protected: false },
  ]
  assert.deepEqual(ids(runs), ['running', 'pinned', 'protected', 'archived'])
})

test('a held worker keeps its plain conductor and the conductor\'s other workers', () => {
  const runs = [
    { id: 'c1', status: 'done' },
    { id: 'c1w', status: 'done', pinned: true, conductor_run_id: 'c1' },
    { id: 'c2', status: 'done' },
    { id: 'c2w', status: 'done', archived_at: 't', conductor_run_id: 'c2' },
    { id: 'c3', status: 'done' },
    { id: 'c3w', status: 'done', conductor_run_id: 'c3' },
  ]
  assert.deepEqual(ids(runs), ['c1', 'c1w', 'c2', 'c2w'])
})

test('a held conductor keeps its plain workers', () => {
  const runs = [
    { id: 'c', status: 'done', pinned: true },
    { id: 'w', status: 'done', conductor_run_id: 'c' },
    { id: 'a', status: 'done', archived_at: 't' },
    { id: 'aw', status: 'error', conductor_run_id: 'a' },
  ]
  assert.deepEqual(ids(runs), ['c', 'w', 'a', 'aw'])
})
