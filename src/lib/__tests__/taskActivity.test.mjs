// Unit tests for lib/taskActivity.ts (UX-110): what a running sub-agent is doing.
// Run: node --test src/lib/__tests__/taskActivity.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { taskDoing } from '../taskActivity.ts'

test('a running task shows its progress summary first', () => {
  assert.deepEqual(taskDoing({ summary: 'Reading the sidecar options', lastTool: 'Read', toolUses: 4 }), {
    text: 'Reading the sidecar options',
    isSummary: true,
  })
})

test('without a summary it falls back to the last tool', () => {
  assert.deepEqual(taskDoing({ lastTool: 'Grep', toolUses: 2 }), { text: 'Grep', isSummary: false })
})

test('nothing to show: no progress, nothing reported, or the task ended', () => {
  assert.equal(taskDoing(undefined), undefined)
  assert.equal(taskDoing({ toolUses: 3 }), undefined)
  assert.equal(taskDoing({ summary: 'Wrapping up', lastTool: 'Edit', done: true }), undefined)
})
