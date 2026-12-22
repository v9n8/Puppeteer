// Unit tests for lib/diffAnchor.ts (TU-02: comment on diff lines as a quote).
// Run: node --test src/lib/__tests__/diffAnchor.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { diffLineAttrs, diffLineText, diffQuote, diffTextAttr } from '../diffAnchor.ts'

let order = 0
const line = (kind, oldNo, newNo, text, path = 'src/a.ts') => ({ path, kind, oldNo, newNo, order: order++, text })

test('diffLineAttrs: one attribute per field, missing numbers empty', () => {
  assert.deepEqual(diffLineAttrs('add', null, 7, 3), {
    'data-line-kind': 'add', 'data-line-old': '', 'data-line-new': '7', 'data-line-order': '3',
  })
  assert.equal(diffLineAttrs('del', 4, undefined, 0)['data-line-old'], '4')
})

test('empty input → null', () => {
  assert.equal(diffQuote([], true), null)
})

test('add + ctx lines → new side, range from their new numbers', () => {
  const q = diffQuote([line('ctx', 10, 12, 'a'), line('add', null, 13, 'b'), line('add', null, 14, 'c')], true)
  assert.deepEqual(q, { path: 'src/a.ts', lines: { start: 12, end: 14 }, excerpt: ' a\n+b\n+c' })
})

test('only removed lines → old side with old numbers', () => {
  const q = diffQuote([line('del', 5, null, 'x'), line('del', 6, null, 'y')], true)
  assert.deepEqual(q, { path: 'src/a.ts', side: 'old', lines: { start: 5, end: 6 }, excerpt: '-x\n-y' })
})

test('mixed del + add → new side, excerpt keeps the removed lines', () => {
  const q = diffQuote([line('del', 5, null, 'old'), line('add', null, 5, 'new')], true)
  assert.deepEqual(q, { path: 'src/a.ts', lines: { start: 5, end: 5 }, excerpt: '-old\n+new' })
})

test('two hunks → min..max of the chosen numbers', () => {
  const q = diffQuote([line('add', null, 3, 'a'), line('add', null, 40, 'b')], true)
  assert.deepEqual(q.lines, { start: 3, end: 40 })
})

test('single line → start equals end', () => {
  assert.deepEqual(diffQuote([line('ctx', 8, 9, 'k')], true).lines, { start: 9, end: 9 })
})

test('CRLF text: one trailing \\r dropped per line', () => {
  assert.equal(diffQuote([line('add', null, 1, 'a\r'), line('ctx', 1, 2, 'b\r')], true).excerpt, '+a\n b')
})

test('split view duplicates (same order) count once and sort by order', () => {
  const ctxL = { path: 'p', kind: 'ctx', oldNo: 1, newNo: 1, order: 2, text: 'c' }
  const add = { path: 'p', kind: 'add', oldNo: null, newNo: 2, order: 3, text: 'n' }
  const del = { path: 'p', kind: 'del', oldNo: 2, newNo: null, order: 1, text: 'o' }
  const q = diffQuote([add, ctxL, { ...ctxL }, del], true)
  assert.equal(q.excerpt, '-o\n c\n+n')
  assert.deepEqual(q.lines, { start: 1, end: 2 })
})

test('lines of a second file are dropped', () => {
  const q = diffQuote([line('add', null, 1, 'a'), line('add', null, 9, 'z', 'src/b.ts')], true)
  assert.deepEqual(q, { path: 'src/a.ts', lines: { start: 1, end: 1 }, excerpt: '+a' })
})

test('realLines false → no line range', () => {
  assert.deepEqual(diffQuote([line('del', 2, null, 'x')], false), { path: 'src/a.ts', side: 'old', excerpt: '-x' })
})

test('a chosen line without a number → no line range', () => {
  assert.equal(diffQuote([line('add', null, null, 'a')], true).lines, undefined)
})

test('line text: an empty line is marked, a line of one space stays one space', () => {
  assert.deepEqual(diffTextAttr(''), { 'data-line-text': 'empty' })
  assert.deepEqual(diffTextAttr(' '), { 'data-line-text': '' })
  assert.equal(diffLineText('empty', ' '), '')
  assert.equal(diffLineText('', ' '), ' ')
  assert.equal(diffQuote([line('ctx', 1, 1, diffLineText('', ' '))], true).excerpt, '  ')
})
