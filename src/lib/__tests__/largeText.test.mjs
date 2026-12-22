// Unit tests for lib/largeText.ts (the large-text renderer's pure helpers).
// Run: node --test src/lib/__tests__/largeText.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { MAX_SCROLL_PX, charIndex, missingRanges, scrollTopFor, scrollWindow, tailByDefault, tailStep, trimLineCache } from '../largeText.ts'

test('scrollWindow: the rows in view plus overscan, at their pixel offset', () => {
  const w = scrollWindow({ scrollTop: 200, viewport: 100, rowH: 20, lineCount: 1000, overscan: 5 })
  assert.deepEqual(w, { first: 5, last: 20, top: 100, height: 20_000 })
  // Clamped at both ends.
  assert.deepEqual(scrollWindow({ scrollTop: 0, viewport: 100, rowH: 20, lineCount: 3, overscan: 5 }), { first: 0, last: 3, top: 0, height: 60 })
  assert.deepEqual(scrollWindow({ scrollTop: 0, viewport: 100, rowH: 20, lineCount: 0, overscan: 5 }), { first: 0, last: 0, top: 0, height: 0 })
})

test('scrollWindow scales past the max height', () => {
  const lineCount = 10_000_000
  const rowH = 20
  const viewport = 500
  const top = scrollWindow({ scrollTop: 0, viewport, rowH, lineCount, overscan: 0 })
  assert.equal(top.height, MAX_SCROLL_PX)
  assert.equal(top.first, 0)
  // At the very bottom the last line is in the window and placed inside the scroll height.
  const end = scrollWindow({ scrollTop: MAX_SCROLL_PX - viewport, viewport, rowH, lineCount, overscan: 0 })
  assert.equal(end.last, lineCount)
  assert.ok(end.top + (end.last - end.first) * rowH <= MAX_SCROLL_PX + rowH, `${end.top}`)
  // Halfway scrolls to about half the lines.
  const mid = scrollWindow({ scrollTop: (MAX_SCROLL_PX - viewport) / 2, viewport, rowH, lineCount, overscan: 0 })
  assert.ok(Math.abs(mid.first - lineCount / 2) < lineCount / 100, `${mid.first}`)
})

test('scrollTopFor is the inverse of scrollWindow, scaled or not', () => {
  for (const lineCount of [1000, 10_000_000]) {
    const box = { viewport: 500, rowH: 20, lineCount }
    for (const line of [0, 400, Math.floor(lineCount / 3)]) {
      const w = scrollWindow({ ...box, scrollTop: scrollTopFor(line, box), overscan: 0 })
      assert.ok(Math.abs(w.first - line) <= 1, `${lineCount}: ${line} → ${w.first}`)
    }
  }
})

test('missingRanges: contiguous holes of [first, last)', () => {
  const have = new Set([2, 3, 7])
  assert.deepEqual(missingRanges(0, 10, (i) => have.has(i)), [[0, 2], [4, 7], [8, 10]])
  assert.deepEqual(missingRanges(2, 4, (i) => have.has(i)), [])
  assert.deepEqual(missingRanges(5, 5, () => false), [])
})

test('tailStep: growth, nothing new, and shrink or same-size rewrite resets', () => {
  const prev = { size: 100, mtimeMs: 1, lineCount: 10, built: 1 }
  assert.equal(tailStep(prev, { ...prev }), 'same')
  assert.equal(tailStep(prev, { size: 150, mtimeMs: 2, lineCount: 12, built: 1 }), 'grown')
  assert.equal(tailStep(prev, { size: 50, mtimeMs: 2, lineCount: 5, built: 1 }), 'reset')
  // Cut shorter, even with as many lines (rewritten shorter lines).
  assert.equal(tailStep(prev, { size: 50, mtimeMs: 2, lineCount: 10, built: 1 }), 'reset')
  assert.equal(tailStep(prev, { size: 100, mtimeMs: 2, lineCount: 10, built: 1 }), 'reset')
  // Bigger but fewer lines: replaced, not appended.
  assert.equal(tailStep(prev, { size: 150, mtimeMs: 2, lineCount: 3, built: 1 }), 'reset')
  // Bigger, more lines, but the backend saw the old bytes change (a replaced file): re-indexed.
  assert.equal(tailStep(prev, { size: 150, mtimeMs: 2, lineCount: 12, built: 2 }), 'reset')
})

test('charIndex counts astral chars as one column', () => {
  assert.equal(charIndex('abc', 2), 2)
  assert.equal(charIndex('😀😀x', 2), 4)
  assert.equal(charIndex('日本 ERROR', 3), 3)
  assert.equal(charIndex('ab', 9), 2)
})

test('tail is on for .log/.out only', () => {
  for (const p of ['app.log', 'logs/APP.LOG', 'build.out', 'C:\\logs\\x.Out']) assert.equal(tailByDefault(p), true, p)
  for (const p of ['a.txt', 'log', 'a.logs', 'a.log.1', 'out.csv']) assert.equal(tailByDefault(p), false, p)
})

test('trimLineCache drops the lines farthest from the window', () => {
  const keys = Array.from({ length: 10 }, (_, i) => i * 10) // 0..90
  assert.deepEqual(trimLineCache(keys, 40, 50, 20), [])
  const drop = trimLineCache(keys, 40, 50, 4)
  assert.equal(drop.length, 6)
  for (const k of [40, 30, 50]) assert.ok(!drop.includes(k), `${k} kept`)
  assert.ok(drop.includes(0) && drop.includes(90))
})
