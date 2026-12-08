// Unit tests for lib/steerReturn.ts (what became of a steer, and where a
// returned one goes).
// Run: node --test src/lib/__tests__/steerReturn.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseSteerOutcome } from '../steerReturn.ts'

test('parseSteerOutcome accepts the four answers of steer_run', () => {
  for (const v of ['steered', 'no_turn', 'ended', 'refused']) assert.equal(parseSteerOutcome(v), v)
})

test('parseSteerOutcome throws on anything else, so the send reads as failed', () => {
  for (const v of [undefined, null, '', 'taken', 1, {}]) assert.throws(() => parseSteerOutcome(v), /steer outcome/)
})
