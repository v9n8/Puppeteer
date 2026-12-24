// Unit tests for lib/autoGrow.ts (text fields that grow and can be sized by hand).
// Run: node --test src/lib/__tests__/autoGrow.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { COMPOSER_MIN_PX, autoGrowHeight, clampDragHeight, composerMaxHeight, stepDragHeight } from '../autoGrow.ts'

test('without a dragged height: grows with the text up to the cap', () => {
  assert.equal(autoGrowHeight(60, 180), 60)
  assert.equal(autoGrowHeight(400, 180), 180)
})

test('a dragged height is a floor, and may pass the cap', () => {
  assert.equal(autoGrowHeight(60, 180, 120), 120)
  assert.equal(autoGrowHeight(150, 180, 120), 150)
  assert.equal(autoGrowHeight(400, 180, 300), 300)
  assert.equal(autoGrowHeight(400, 180, 100), 180)
})

test('clampDragHeight keeps a drag within its bounds', () => {
  assert.equal(clampDragHeight(10, 44, 600), 44)
  assert.equal(clampDragHeight(900.4, 44, 600), 600)
  assert.equal(clampDragHeight(250.6, 44, 600), 251)
  assert.equal(clampDragHeight(250, 44, 20), 44)
})

test('stepDragHeight: ArrowUp is one step taller, ArrowDown one step shorter', () => {
  assert.equal(stepDragHeight(100, 'ArrowUp', 24, 44, 600), 124)
  assert.equal(stepDragHeight(100, 'ArrowDown', 24, 44, 600), 76)
})

test('stepDragHeight stays within the drag bounds', () => {
  assert.equal(stepDragHeight(50, 'ArrowDown', 24, 44, 600), 44)
  assert.equal(stepDragHeight(590, 'ArrowUp', 24, 44, 600), 600)
  // A window too short for the minimum: the minimum wins, as for a drag.
  assert.equal(stepDragHeight(30, 'ArrowUp', 24, 44, 20), 44)
})

test('stepDragHeight never moves against its key', () => {
  // A floor set in a taller window, above this window's cap.
  assert.equal(stepDragHeight(840, 'ArrowUp', 24, 44, 504), 840)
  assert.equal(stepDragHeight(840, 'ArrowDown', 24, 44, 504), 504)
  assert.equal(stepDragHeight(50, 'ArrowUp', 24, 44, 20), 50)
  // Below the minimum, ArrowDown does not grow it.
  assert.equal(stepDragHeight(30, 'ArrowDown', 24, 44, 600), 30)
})

test('stepDragHeight ignores every other key', () => {
  for (const key of ['Home', 'End', 'Enter', 'a', 'ArrowLeft']) {
    assert.equal(stepDragHeight(100, key, 24, 44, 600), null)
  }
})

test('the composer\'s drag bounds: 44 px up to 70 % of the window', () => {
  assert.equal(COMPOSER_MIN_PX, 44)
  assert.equal(composerMaxHeight(1000), 700)
  assert.equal(composerMaxHeight(901), 631)
})
