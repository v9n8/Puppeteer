// Unit tests for lib/runningDuration.ts: how a running counter shows a duration.
// Run: node --test src/lib/__tests__/runningDuration.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { formatRunningDuration } from '../runningDuration.ts'
import { formatActivityDuration } from '../turnActivity.ts'

test('formatRunningDuration counts whole seconds, then spaced minutes, then hours', () => {
  assert.equal(formatRunningDuration(9_000), '9s')
  assert.equal(formatRunningDuration(9_900), '9s')
  assert.equal(formatRunningDuration(0), '0s')
  assert.equal(formatRunningDuration(130_000), '2m 10s')
  assert.equal(formatRunningDuration(3_599_000), '59m 59s')
  assert.equal(formatRunningDuration(3_900_000), '1h 05m')
  // A clock a little behind the backend's never reads negative.
  assert.equal(formatRunningDuration(-5_000), '0s')
})

test('from one minute on, a running label reads the same as the finished one', () => {
  // A foreground sub-agent that finishes at the time its row was counting.
  assert.equal(formatRunningDuration(861_145), '14m 21s')
  assert.equal(formatActivityDuration(861_145), '14m 21s')
  for (let s = 60; s < 7200; s++) {
    assert.equal(formatRunningDuration(s * 1000), formatActivityDuration(s * 1000), `${s}s`)
  }
})
