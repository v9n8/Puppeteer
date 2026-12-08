// Unit tests for lib/permissionFocus.ts (wiring of the macOS focus hand-back).
// Run: node --test src/lib/__tests__/permissionFocus.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { tagFromWindow, answeredInWindow, captureFocus, releaseFocus } from '../permissionFocus.ts'

// Silence the expected error logs of the failure tests, and count them.
function withQuietErrors(fn) {
  return async () => {
    const original = console.error
    const logged = []
    console.error = (...args) => void logged.push(args)
    try {
      await fn(logged)
    } finally {
      console.error = original
    }
  }
}

test('an answer tagged by the permission window counts for the request it shows', () => {
  const payload = tagFromWindow({ request_id: 'r1', decision: 'allow', remember: false })
  assert.equal(payload.fromWindow, true)
  assert.equal(payload.decision, 'allow')
  assert.equal(answeredInWindow('r1', payload), true)
})

test('an untagged answer (in-conversation block) never counts as answered in the window', () => {
  assert.equal(answeredInWindow('r1', { request_id: 'r1', decision: 'allow', remember: false }), false)
  assert.equal(answeredInWindow('r1', { request_id: 'r1', answers: {}, fromWindow: 'yes' }), false)
})

test('a tagged answer for another request than the one shown does not count', () => {
  assert.equal(answeredInWindow('r2', tagFromWindow({ request_id: 'r1', answers: {} })), false)
  assert.equal(answeredInWindow(null, tagFromWindow({ request_id: 'r1', answers: {} })), false)
})

test('capture calls the local command with the window label', async () => {
  const calls = []
  await captureFocus(async (cmd, args) => void calls.push([cmd, args]), 'remote-permission-abc')
  assert.deepEqual(calls, [['permission_focus_capture', { label: 'remote-permission-abc' }]])
})

test(
  'a failed capture is logged and does not throw',
  withQuietErrors(async (logged) => {
    await captureFocus(async () => {
      throw new Error('boom')
    }, 'permission-abc')
    assert.equal(logged.length, 1)
    assert.match(String(logged[0][0]), /permission-abc/)
  }),
)

test('release passes the answered flag and returns whether focus was handed back', async () => {
  const calls = []
  const handedBack = await releaseFocus(async (cmd, args) => {
    calls.push([cmd, args])
    return true
  }, 'permission-abc', true)
  assert.equal(handedBack, true)
  assert.deepEqual(calls, [['permission_focus_release', { label: 'permission-abc', answered: true }]])
  assert.equal(await releaseFocus(async () => false, 'permission-abc', false), false)
})

test(
  'a failed release is logged and reports no hand-back, so the close goes on',
  withQuietErrors(async (logged) => {
    const handedBack = await releaseFocus(async () => {
      throw new Error('not a permission window')
    }, 'permission-abc', true)
    assert.equal(handedBack, false)
    assert.equal(logged.length, 1)
    assert.match(String(logged[0][0]), /permission-abc/)
  }),
)
