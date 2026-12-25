// Unit tests for controller/gapThrottle.ts: a burst of Host gap notices costs
// one history replay, and a notice inside the throttle window is deferred to
// the window's end, never dropped.
// Run: node --test src/lib/__tests__/controllerGapThrottle.test.mjs
import { test, mock } from 'node:test'
import assert from 'node:assert/strict'
import { gapThrottle } from '../../controller/gapThrottle.ts'

const WINDOW = 3_000

function setup(t) {
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'], now: 1_000_000 })
  const fire = mock.fn()
  return { fire, gaps: gapThrottle(fire, WINDOW) }
}

test('the first notice replays at once', (t) => {
  const { fire, gaps } = setup(t)
  gaps.notice()
  assert.equal(fire.mock.callCount(), 1)
})

test('a notice inside the window replays once at its end', (t) => {
  const { fire, gaps } = setup(t)
  gaps.notice()
  t.mock.timers.tick(1_500)
  gaps.notice()
  gaps.notice()
  assert.equal(fire.mock.callCount(), 1, 'no second replay inside the window')
  t.mock.timers.tick(1_499)
  assert.equal(fire.mock.callCount(), 1)
  t.mock.timers.tick(1)
  assert.equal(fire.mock.callCount(), 2, 'one deferred replay covers both late notices')
  t.mock.timers.tick(WINDOW * 2)
  assert.equal(fire.mock.callCount(), 2, 'nothing more without a new notice')
})

test('the deferred replay starts a new window', (t) => {
  const { fire, gaps } = setup(t)
  gaps.notice()
  t.mock.timers.tick(1_000)
  gaps.notice()
  t.mock.timers.tick(2_000)
  assert.equal(fire.mock.callCount(), 2)
  t.mock.timers.tick(1_000)
  gaps.notice()
  assert.equal(fire.mock.callCount(), 2, 'inside the window of the deferred replay')
  t.mock.timers.tick(2_000)
  assert.equal(fire.mock.callCount(), 3)
})

test('a notice after the window replays at once', (t) => {
  const { fire, gaps } = setup(t)
  gaps.notice()
  t.mock.timers.tick(WINDOW)
  gaps.notice()
  assert.equal(fire.mock.callCount(), 2)
})

test('cancel drops a deferred replay', (t) => {
  const { fire, gaps } = setup(t)
  gaps.notice()
  t.mock.timers.tick(500)
  gaps.notice()
  gaps.cancel()
  t.mock.timers.tick(WINDOW)
  assert.equal(fire.mock.callCount(), 1)
})
