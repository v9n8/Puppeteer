// Unit tests for lib/turnTimes.ts (the times on the row under a chat turn).
// Run: node --test src/lib/__tests__/turnTimes.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { answerTime, promptTime } from '../turnTimes.ts'

// Local-time constructors keep the tests independent of the machine's zone.
const at = (y, mo, d, h, mi, s = 0) => new Date(y, mo - 1, d, h, mi, s).getTime()

test('a prompt shows its clock time, the date and time on hover', () => {
  assert.deepEqual(promptTime(at(2026, 12, 21, 14, 32, 7)), { text: '14:32', full: '21/12/2026 14:32' })
})

test('a prompt from another day shows only its clock time too, the date on hover', () => {
  assert.deepEqual(promptTime(at(2026, 12, 20, 23, 59, 1)), { text: '23:59', full: '20/12/2026 23:59' })
  assert.deepEqual(promptTime(at(2025, 12, 21, 14, 32)), { text: '14:32', full: '21/12/2025 14:32' })
})

test('a prompt without a time has no label', () => {
  assert.equal(promptTime(undefined), null)
  assert.equal(promptTime(Number.NaN), null)
})

test('an answer shows only its length, the finish time on hover', () => {
  assert.deepEqual(answerTime(161_000, at(2026, 12, 21, 14, 35, 9)), { text: '2m 41s', full: '21/12/2026 14:35:09' })
  assert.deepEqual(answerTime(850, undefined), { text: '850ms' })
})

test('an answer without a length has no label, even with a finish time', () => {
  assert.equal(answerTime(undefined, at(2026, 12, 21, 14, 35)), null)
  assert.equal(answerTime(-1, undefined), null)
})
