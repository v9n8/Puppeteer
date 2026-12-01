import test from 'node:test'
import assert from 'node:assert/strict'
import { thinkingOpen } from '../thinkingFold.ts'

test('thinkingOpen: expand all opens a finished thinking entry', () => {
  assert.equal(thinkingOpen({ expandAll: true }), true)
  assert.equal(thinkingOpen({ expandAll: true, streaming: false, findHit: false }), true)
})

test('thinkingOpen: without expand all the old rules stand', () => {
  assert.equal(thinkingOpen({ expandAll: false }), false)
  assert.equal(thinkingOpen({ expandAll: false, streaming: true }), true)
  assert.equal(thinkingOpen({ expandAll: false, findHit: true }), true)
})

test('thinkingOpen: a choice made after the toggle still wins', () => {
  assert.equal(thinkingOpen({ expandAll: true, choice: false }), false)
  assert.equal(thinkingOpen({ expandAll: false, streaming: true, choice: false }), false)
  assert.equal(thinkingOpen({ expandAll: false, choice: true }), true)
})
