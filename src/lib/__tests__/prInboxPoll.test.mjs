// Unit tests for lib/prInboxPoll.ts (poll period choices, "Updated …" label).
// Run: node --test src/lib/__tests__/prInboxPoll.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { POLL_MINUTES_SETTING, POLL_MINUTE_OPTIONS, parsePollMinutes, updatedAgo } from '../prInboxPoll.ts'

test('the choices are Off, 2, 5, 15 and 30 minutes', () => {
  assert.deepEqual([...POLL_MINUTE_OPTIONS], [0, 2, 5, 15, 30])
})

test('parsePollMinutes reads the allowed values and defaults to 5, like the backend', () => {
  assert.equal(parsePollMinutes('0'), 0)
  assert.equal(parsePollMinutes(' 15 '), 15)
  for (const v of ['2', '5', '30']) assert.equal(parsePollMinutes(v), Number(v))
  for (const v of [undefined, null, '', '7', 'abc', '-1', '5.0']) assert.equal(parsePollMinutes(v), 5, String(v))
})

test('the setting key matches the backend constant', () => {
  const rust = readFileSync(new URL('../../../src-tauri/src/pr_inbox/mod.rs', import.meta.url), 'utf8')
  assert.match(rust, new RegExp(`POLL_MINUTES_KEY: &str = "${POLL_MINUTES_SETTING}"`))
})

test('updatedAgo picks the relative-time label', () => {
  const at = Date.parse('2026-12-22T10:00:00Z')
  const iso = '2026-12-22T10:00:00.123+00:00'
  assert.deepEqual(updatedAgo(iso, at + 30_000), { key: 'prInbox.justNow', params: {} })
  assert.deepEqual(updatedAgo(iso, at + 5 * 60_000), { key: 'prInbox.minsAgo', params: { mins: 4 } })
  assert.deepEqual(updatedAgo(iso, at + 3 * 3_600_000 + 1_000), { key: 'prInbox.hoursAgo', params: { hours: 3 } })
  assert.deepEqual(updatedAgo(iso, at + 2 * 86_400_000 + 1_000), { key: 'prInbox.daysAgo', params: { days: 2 } })
  // A clock a little behind the backend's never reads as negative.
  assert.deepEqual(updatedAgo(iso, at - 5_000), { key: 'prInbox.justNow', params: {} })
})
