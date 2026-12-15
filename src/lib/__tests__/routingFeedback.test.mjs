// Unit tests for lib/routingFeedback.ts (👍 / 👎 on result cards, QO-08).
// Run: node --test src/lib/__tests__/routingFeedback.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'

const { nextRating, ratingOf, ratingTitleKey } = await import('../routingFeedback.ts')

test('a card finds its own work, and nothing for work that has not ended', () => {
  const list = [
    { target: 'w1', kind: 'worker', value: null },
    { target: 'toolu_a', kind: 'subagent', value: -1 },
  ]
  assert.deepEqual(ratingOf(list, 'toolu_a'), { target: 'toolu_a', kind: 'subagent', value: -1 })
  assert.equal(ratingOf(list, 'w1')?.value, null)
  assert.equal(ratingOf(list, 'toolu_open'), undefined)
  assert.equal(ratingOf([], 'w1'), undefined)
})

test('a click sets its rating, and a click on the one set removes it', () => {
  assert.equal(nextRating(null, 1), 1)
  assert.equal(nextRating(null, -1), -1)
  assert.equal(nextRating(-1, 1), 1)
  assert.equal(nextRating(1, -1), -1)
  assert.equal(nextRating(1, 1), 0)
  assert.equal(nextRating(-1, -1), 0)
})

test('each button says what a click on it does now', () => {
  assert.equal(ratingTitleKey(null, 1), 'routingFeedback.good')
  assert.equal(ratingTitleKey(null, -1), 'routingFeedback.bad')
  assert.equal(ratingTitleKey(-1, 1), 'routingFeedback.good')
  assert.equal(ratingTitleKey(1, 1), 'routingFeedback.clear')
  assert.equal(ratingTitleKey(-1, -1), 'routingFeedback.clear')
})
