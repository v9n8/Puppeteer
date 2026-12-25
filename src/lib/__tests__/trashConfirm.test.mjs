// Unit tests for lib/trashConfirm.ts (when a move to the Trash asks first).
// Run: node --test src/lib/__tests__/trashConfirm.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { runningSessionCount, trashAsksFirst } from '../trashConfirm.ts'

test('nothing running and an Undo toast: no question', () => {
  assert.equal(trashAsksFirst(false), false)
  assert.equal(trashAsksFirst(0), false)
  assert.equal(trashAsksFirst(false, true), false)
})

test('something running: asks, since Undo does not restart it', () => {
  assert.equal(trashAsksFirst(true), true)
  assert.equal(trashAsksFirst(2), true)
})

test('no Undo toast: asks even when nothing runs', () => {
  assert.equal(trashAsksFirst(false, false), true)
  assert.equal(trashAsksFirst(0, false), true)
})

test('counts only the running Sessions of that Project', () => {
  const live = new Map([
    ['a', { projectId: 'p1', status: 'running' }],
    ['b', { projectId: 'p1', status: 'idle' }],
    ['c', { projectId: 'p2', status: 'running' }],
    ['d', { projectId: 'p1', status: 'running' }],
  ])
  assert.equal(runningSessionCount(live.values(), 'p1'), 2)
  assert.equal(runningSessionCount(live.values(), 'p2'), 1)
  assert.equal(runningSessionCount(live.values(), 'p3'), 0)
  assert.equal(runningSessionCount([], 'p1'), 0)
})
