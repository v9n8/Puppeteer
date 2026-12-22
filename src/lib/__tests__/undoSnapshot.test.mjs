// Unit tests for lib/undoSnapshot.ts (what a bulk action remembers to undo itself).
// Run: node --test src/lib/__tests__/undoSnapshot.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { captureField, captureUnread } from '../undoSnapshot.ts'

test('each run keeps its own flag; a missing flag is null', () => {
  const runs = [
    { id: '1', flag_id: 'a' },
    { id: '2', flag_id: 'b' },
    { id: '3', flag_id: null },
    { id: '4' },
    { id: '5', flag_id: 'c' },
  ]
  assert.deepEqual(captureField(runs, 'flag_id'), [
    { id: '1', value: 'a' },
    { id: '2', value: 'b' },
    { id: '3', value: null },
    { id: '4', value: null },
    { id: '5', value: 'c' },
  ])
})

test('pinned and protected are captured per run', () => {
  const runs = [{ id: '1', pinned: true, protected: false }, { id: '2', pinned: false, protected: true }]
  assert.deepEqual(captureField(runs, 'pinned').map((s) => s.value), [true, false])
  assert.deepEqual(captureField(runs, 'protected').map((s) => s.value), [false, true])
})

test('the unread mark is read through isUnread, per run', () => {
  const unread = new Set(['2'])
  assert.deepEqual(captureUnread([{ id: '1' }, { id: '2' }], (id) => unread.has(id)), [
    { id: '1', unread: false },
    { id: '2', unread: true },
  ])
})

test('nothing picked, nothing captured', () => {
  assert.deepEqual(captureField([], 'flag_id'), [])
  assert.deepEqual(captureUnread([], () => true), [])
})
