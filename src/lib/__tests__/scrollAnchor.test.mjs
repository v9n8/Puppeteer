// Unit tests for lib/scrollAnchor.ts (keeping the reading position across a resize).
// Run: node --test src/lib/__tests__/scrollAnchor.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { anchoredScrollTop, captureAnchor, outputBlocks } from '../scrollAnchor.ts'

// An element with a fixed rect and the given children.
function node(top, height, children = []) {
  return { children, getBoundingClientRect: () => ({ top, bottom: top + height, height }) }
}

test('outputBlocks descends through single-child wrappers', () => {
  const a = node(0, 10)
  const b = node(10, 10)
  const root = node(0, 100, [node(0, 100, [node(0, 100, [a, b])])])
  assert.deepEqual(outputBlocks(root), [a, b])
})

test('captureAnchor pins to the bottom when stuck', () => {
  assert.deepEqual(captureAnchor(node(0, 100, [node(0, 10), node(10, 10)]), true), { bottom: true })
})

test('captureAnchor takes the first visible, non-empty block and its offset', () => {
  // The scroll box's top is at 100; `above` ends before it and `empty` has no height.
  const above = node(40, 50)
  const empty = node(110, 0)
  const inView = node(120, 30)
  const anchor = captureAnchor(node(100, 500, [above, empty, inView]), false)
  assert.equal(anchor.el, inView)
  assert.equal(anchor.offset, 20)
})

test('captureAnchor has no anchor when every block is above the view', () => {
  assert.equal(captureAnchor(node(100, 500, [node(0, 50), node(50, 40)]), false), null)
})

test('anchoredScrollTop returns the bottom for a bottom anchor', () => {
  const el = { ...node(0, 500), scrollHeight: 2000, scrollTop: 300 }
  assert.equal(anchoredScrollTop(el, { bottom: true }), 2000)
})

test('anchoredScrollTop shifts scrollTop by how far the anchor moved, null when it stayed', () => {
  const el = { ...node(100, 500), scrollHeight: 2000, scrollTop: 300 }
  assert.equal(anchoredScrollTop(el, { el: node(150, 30), offset: 20 }), 330)
  assert.equal(anchoredScrollTop(el, { el: node(120, 30), offset: 20 }), null)
})
