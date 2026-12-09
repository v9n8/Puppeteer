// Unit tests for lib/itemPrefillAck.ts (the "new note" window's answer to a prefill, and the
// opener's wait for that answer and for a closing window to be gone).
// Run: node --test src/lib/__tests__/itemPrefillAck.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { needsFreshWindow, prefillAckWaiter, prefillAnswer, waitUntilGone } from '../itemPrefillAck.ts'

test('prefillAnswer: a window that asked to close answers "closing", any other "accepted"', () => {
  assert.equal(prefillAnswer(true), 'closing')
  // Open, or in the wait after a save (the prefill cancels that close), or fields already
  // filled (never clobbered): taken either way.
  assert.equal(prefillAnswer(false), 'accepted')
})

test('needsFreshWindow: only an "accepted" answer keeps the prefill in the open window', () => {
  assert.equal(needsFreshWindow('accepted'), false)
  assert.equal(needsFreshWindow('closing'), true)
  assert.equal(needsFreshWindow(null), true) // no answer in time
})

test('prefillAckWaiter: the first answer to this request wins; others are ignored', async () => {
  const { onAck, answer } = prefillAckWaiter('r1', 1000)
  onAck(null)
  onAck({ requestId: 'r0', answer: 'accepted' }) // another opener's request
  onAck({ requestId: 'r1', answer: 'bogus' })
  onAck({ requestId: 'r1', answer: 'closing' })
  onAck({ requestId: 'r1', answer: 'accepted' })
  assert.equal(await answer, 'closing')
})

test('prefillAckWaiter: no answer in time → null', async () => {
  const { onAck, answer } = prefillAckWaiter('r1', 10)
  onAck({ requestId: 'r2', answer: 'accepted' })
  assert.equal(await answer, null)
})

test('waitUntilGone: true once the window is gone, false when it stays past the bound', async () => {
  let checks = 0
  assert.equal(await waitUntilGone(async () => ++checks >= 3, 1000, 1), true)
  assert.equal(checks, 3)
  let stays = 0
  assert.equal(await waitUntilGone(async () => (stays++, false), 20, 5), false)
  assert.ok(stays >= 2)
})
