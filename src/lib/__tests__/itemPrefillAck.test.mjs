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

test('waitUntilGone: true once the window is gone, false when it stays past the bound', async (t) => {
  // Fake clock: with real time one sleep can outlast the whole window on a busy machine.
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'], now: 0 })
  // Runs the wait to its end, moving the clock `stepMs` at a time. setImmediate is not mocked,
  // so the awaited check and the loop body run between ticks.
  const drive = async (promise, stepMs) => {
    let done = false
    let value
    let error
    promise.then(
      (v) => {
        done = true
        value = v
      },
      (e) => {
        done = true
        error = e
      },
    )
    for (let i = 0; i < 100 && !done; i++) {
      await new Promise((r) => setImmediate(r))
      if (!done) t.mock.timers.tick(stepMs)
    }
    assert.ok(done, 'waitUntilGone settled')
    if (error) throw error
    return value
  }
  let checks = 0
  assert.equal(await drive(waitUntilGone(async () => ++checks >= 3, 1000, 1), 1), true)
  assert.equal(checks, 3)
  let stays = 0
  assert.equal(await drive(waitUntilGone(async () => (stays++, false), 20, 5), 5), false)
  assert.equal(stays, 5) // checks at 0, 5, 10, 15 and 20 ms; the 20 ms one is past the bound
})
