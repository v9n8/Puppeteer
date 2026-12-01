// Unit tests for lib/fetchInput.ts (whether the Fetch box holds something a fetch can use).
// Run: node --test src/lib/__tests__/fetchInput.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { linkedIssueNumber } from '../fetchInput.ts'

test('linkedIssueNumber: a positive number is the linked issue', () => {
  assert.equal(linkedIssueNumber('12'), 12)
  assert.equal(linkedIssueNumber('  7 '), 7)
})

test('linkedIssueNumber: empty, zero, negative or not a number is no issue', () => {
  for (const input of ['', '   ', '0', '-3', 'abc']) assert.equal(linkedIssueNumber(input), null, input)
})
