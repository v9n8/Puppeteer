// Unit tests for lib/permissionWindowRestore.ts (when a minimized permission window comes back).
// Run: node --test src/lib/__tests__/permissionWindowRestore.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { isNewHead, shouldBringBack, bringBackWithoutFocus } from '../permissionWindowRestore.ts'

test('a head is new only when it differs from the last shown one', () => {
  assert.equal(isNewHead(null, 'a'), true)
  assert.equal(isNewHead('a', 'a'), false)
  assert.equal(isNewHead('a', 'b'), true)
  assert.equal(isNewHead('a', null), false)
  assert.equal(isNewHead(null, null), false)
})

test('bring back only for a new request on a minimized window', () => {
  assert.equal(shouldBringBack(true, true), true)
  assert.equal(shouldBringBack(true, false), false)
  assert.equal(shouldBringBack(false, true), false)
  assert.equal(shouldBringBack(false, false), false)
})

test('bringing back unminimizes then shows, and never takes focus', async () => {
  const calls = []
  const win = {
    unminimize: async () => void calls.push('unminimize'),
    show: async () => void calls.push('show'),
    setFocus: async () => {
      throw new Error('setFocus must not be called')
    },
  }
  await bringBackWithoutFocus(win)
  assert.deepEqual(calls, ['unminimize', 'show'])
})
