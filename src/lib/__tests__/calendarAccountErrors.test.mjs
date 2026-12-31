// Unit tests for lib/calendarAccountErrors.ts: the rate-limit countdown and its
// automatic retry, the name a "sign in again" row shows, and where it signs in.
// Run: node --test src/lib/__tests__/calendarAccountErrors.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  RATE_LIMIT_DEFAULT_SECS,
  accountDisplayName,
  reloginTarget,
  retryDelaySecs,
  secondsLeft,
  tickRateLimit,
} from '../calendarAccountErrors.ts'

const limited = (id, secs = null) => ({ account_id: id, account_label: id, code: 'rate_limit', message: 'm', retry_after_secs: secs })

test('the wait is Google\'s Retry-After, else 30 seconds', () => {
  assert.equal(retryDelaySecs({ retry_after_secs: 24 }), 24)
  assert.equal(retryDelaySecs({ retry_after_secs: null }), RATE_LIMIT_DEFAULT_SECS)
  assert.equal(retryDelaySecs({ retry_after_secs: 0 }), 30)
})

test('a new rate limit gets a deadline and is not due yet; other codes are ignored', () => {
  const err = limited('a', 24)
  const auth = { ...limited('b'), code: 'auth' }
  const { deadlines, due } = tickRateLimit(new Map(), [err, auth], 1000)
  assert.deepEqual([...deadlines], [[err, 25_000]])
  assert.deepEqual(due, [])
})

test('the same error keeps its deadline and is due once it passes, then re-armed', () => {
  const err = limited('a', 5)
  let { deadlines } = tickRateLimit(new Map(), [err], 0)
  let tick = tickRateLimit(deadlines, [err], 4_000)
  assert.equal(tick.deadlines.get(err), 5_000)
  assert.deepEqual(tick.due, [])
  tick = tickRateLimit(tick.deadlines, [err], 5_000)
  assert.deepEqual(tick.due, [err])
  // A retry that failed without a new error waits again; it does not fire every second.
  assert.equal(tick.deadlines.get(err), 10_000)
  assert.deepEqual(tickRateLimit(tick.deadlines, [err], 6_000).due, [])
})

test('after a retry the new error object starts a fresh wait', () => {
  const first = limited('a', 5)
  const { deadlines } = tickRateLimit(new Map(), [first], 0)
  const again = limited('a', 40)
  const tick = tickRateLimit(deadlines, [again], 5_000)
  assert.deepEqual(tick.due, [])
  assert.equal(tick.deadlines.get(again), 45_000)
  assert.equal(tick.deadlines.has(first), false)
})

test('an error cleared during the countdown loses its deadline and is never retried', () => {
  const err = limited('a', 5)
  const { deadlines } = tickRateLimit(new Map(), [err], 0)
  const tick = tickRateLimit(deadlines, [], 9_000)
  assert.equal(tick.deadlines.size, 0)
  assert.deepEqual(tick.due, [])
})

test('two rate-limited accounts count down on their own', () => {
  const fast = limited('a', 5)
  const slow = limited('b', 40)
  let tick = tickRateLimit(new Map(), [fast, slow], 0)
  tick = tickRateLimit(tick.deadlines, [fast, slow], 5_000)
  assert.deepEqual(tick.due, [fast])
  assert.equal(tick.deadlines.get(slow), 40_000)
  tick = tickRateLimit(tick.deadlines, [fast, slow], 10_000)
  assert.deepEqual(tick.due, [fast])
  assert.equal(tick.deadlines.get(fast), 15_000)
  tick = tickRateLimit(new Map([[fast, 45_000], [slow, tick.deadlines.get(slow)]]), [fast, slow], 40_000)
  assert.deepEqual(tick.due, [slow])
  assert.equal(tick.deadlines.get(fast), 45_000)
})

test('the seconds left come from the clock, so a throttled timer fires once on return', () => {
  assert.equal(secondsLeft(24_000, 0), 24)
  assert.equal(secondsLeft(24_000, 23_001), 1)
  assert.equal(secondsLeft(24_000, 24_000), 0)
  assert.equal(secondsLeft(24_000, 90_000), 0)
  // The window was hidden for a minute: one retry, then a fresh wait.
  const err = limited('a', 24)
  const { deadlines } = tickRateLimit(new Map(), [err], 0)
  const back = tickRateLimit(deadlines, [err], 60_000)
  assert.deepEqual(back.due, [err])
  assert.equal(secondsLeft(back.deadlines.get(err), 60_000), 24)
})

test('a sign-in row names the account by email, else by its label', () => {
  const accounts = [{ id: 'a', email: 'me@company.com' }, { id: 'b', email: '' }]
  assert.equal(accountDisplayName(accounts, { account_id: 'a', account_label: 'Work' }), 'me@company.com')
  assert.equal(accountDisplayName(accounts, { account_id: 'b', account_label: 'Home' }), 'Home')
  assert.equal(accountDisplayName(accounts, { account_id: 'gone', account_label: 'Old' }), 'Old')
})

test('signing in again happens in place only in the main window for one account', () => {
  assert.deepEqual(reloginTarget(false, ['a']), { kind: 'inPlace', accountId: 'a' })
  assert.deepEqual(reloginTarget(true, ['a']), { kind: 'settings' })
  assert.deepEqual(reloginTarget(false, []), { kind: 'settings' })
  assert.deepEqual(reloginTarget(false, ['a', 'b']), { kind: 'settings' })
})
