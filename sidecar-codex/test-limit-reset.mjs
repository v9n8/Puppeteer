// TR-06: a Codex turn refused by the plan quota carries `limit_blocked`, and
// `limit_resets_at` when its message says when to try again (local time; a
// time well past today means tomorrow). limit-reset.mjs, pure.
import assert from 'node:assert/strict'
import { isUsageLimit, limitFields, parseTryAgainAt } from './limit-reset.mjs'

const noon = new Date(2026, 11, 9, 12, 0, 0)
const local = (d, h, m) => new Date(2026, 11, d, h, m, 0).toISOString()
const usageLimit = (message) => ({ message, codexErrorInfo: 'usageLimitExceeded', additionalDetails: null })

// The quota message, no rate-limit snapshot needed.
assert.deepEqual(limitFields(usageLimit("You've hit your usage limit. Try again at 3:37 PM."), noon),
  { limit_blocked: true, limit_resets_at: local(9, 15, 37) })
// Already past today → tomorrow.
assert.equal(parseTryAgainAt('Try again at 9:05 AM.', noon), local(10, 9, 5))
assert.equal(parseTryAgainAt('try again at 11:59 p.m.', noon), local(9, 23, 59))
assert.equal(parseTryAgainAt('Try again at 12:30 AM', noon), local(10, 0, 30))
// Codex prints minutes only: inside the reset minute (or a few minutes after
// it) the time is today's, not tomorrow's.
const atSecond = (h, m, sec) => new Date(2026, 11, 9, h, m, sec)
assert.equal(parseTryAgainAt('Try again at 3:37 PM.', atSecond(15, 37, 10)), local(9, 15, 37))
assert.equal(parseTryAgainAt('Try again at 3:37 PM.', atSecond(15, 41, 59)), local(9, 15, 37))
assert.equal(parseTryAgainAt('Try again at 3:37 PM.', atSecond(15, 42, 1)), local(10, 15, 37))
// 24-hour form.
assert.equal(parseTryAgainAt('Try again at 15:37.', noon), local(9, 15, 37))
// No clock time.
for (const text of ['Try again later.', 'Try again in 2 hours.', 'Try again at 3', 'Try again at 25:00', '', null]) {
  assert.equal(parseTryAgainAt(text, noon), null, String(text))
}

// HTTP 429 in a one-key object counts; the code alone does too.
assert.ok(isUsageLimit({ responseStreamDisconnected: { httpStatusCode: 429 } }))
assert.ok(isUsageLimit({ usageLimitExceeded: {} }))
assert.ok(!isUsageLimit({ httpConnectionFailed: { httpStatusCode: 502 } }))
assert.ok(!isUsageLimit('contextWindowExceeded'))
// 429 with no time: blocked, but no reset → the app arms nothing.
assert.deepEqual(limitFields({ message: 'Too many requests', codexErrorInfo: { responseStreamDisconnected: { httpStatusCode: 429 } } }, noon),
  { limit_blocked: true })
// Any other failure: nothing added.
assert.deepEqual(limitFields({ message: 'Try again at 3:37 PM.', codexErrorInfo: 'internalServerError' }, noon), {})
assert.deepEqual(limitFields(undefined, noon), {})

console.log(JSON.stringify({ pass: true }))
