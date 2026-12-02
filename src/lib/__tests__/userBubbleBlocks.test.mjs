// Unit tests for lib/userBubbleBlocks.ts (`> ` quotes in a sent prompt's bubble).
// Run: node --test src/lib/__tests__/userBubbleBlocks.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { bubbleBlocks } from '../userBubbleBlocks.ts'

test('a steered quote then the reply: a quote block without `> `, then the reply', () => {
  assert.deepEqual(bubbleBlocks('> Câu hỏi 2: có sửa không?\n\nApprove'), [
    { quote: true, text: 'Câu hỏi 2: có sửa không?' },
    { quote: false, text: 'Approve' },
  ])
})

test('no quote: one plain block, inner blank lines kept', () => {
  assert.deepEqual(bubbleBlocks('a\n\nb'), [{ quote: false, text: 'a\n\nb' }])
})

test('a multi-line quote keeps its lines, a bare `>` line stays as an empty line', () => {
  assert.deepEqual(bubbleBlocks('> one\n>\n> two'), [{ quote: true, text: 'one\n\ntwo' }])
})

test('two quotes with a reply between: four blocks in order', () => {
  assert.deepEqual(bubbleBlocks('> q1\n\nr1\n\n> q2\n\nr2'), [
    { quote: true, text: 'q1' },
    { quote: false, text: 'r1' },
    { quote: true, text: 'q2' },
    { quote: false, text: 'r2' },
  ])
})

test('`>` inside a ``` fence is code, not a quote', () => {
  const text = '```\n> not a quote\n```'
  assert.deepEqual(bubbleBlocks(text), [{ quote: false, text }])
})

test('`>` mid-line is not a quote', () => {
  assert.deepEqual(bubbleBlocks('a > b'), [{ quote: false, text: 'a > b' }])
})

test('empty text: no block', () => {
  assert.deepEqual(bubbleBlocks(''), [])
})
