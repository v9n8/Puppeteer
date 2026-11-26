// Unit tests for thinking blocks that carry no text (only a signature): they
// are neither a step of the turn nor a line on screen, while a block with text,
// or one still streaming, stays both. Covers lib/turnModel `hasThinkingText`,
// the fold in lib/turnActivity and the plain text in lib/entriesPlainText.
// Run: node --test src/lib/__tests__/thinkingEmpty.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { hasThinkingText, isMainStep } from '../turnModel.ts'
import { turnActivity } from '../turnActivity.ts'
import { entriesToPlainText } from '../entriesPlainText.ts'

const user = (text) => ({ kind: 'user', text })
const text = (t) => ({ kind: 'text', text: t })
const thinking = (t, extra = {}) => ({ kind: 'thinking', text: t, ...extra })
const tool = (name) => ({ kind: 'tool', id: name, name, input: {}, result: { content: 'ok', is_error: false } })
const result = () => ({ kind: 'result', text: '', is_error: false })

test('T8: an empty thinking block is not a step: thinking "" → tool → text → result counts 1 step', () => {
  const entries = [user('q'), thinking(''), tool('Bash'), text('A'), result()]
  const map = turnActivity(entries, false)
  assert.equal(map.blocks.length, 1)
  assert.equal(map.blocks[0].steps, 1)
  assert.equal(isMainStep(entries[1]), false)
  assert.equal(hasThinkingText(entries[1]), false, 'the empty block is not shown')
  assert.equal(map.memberOf.has(3), false, 'the answer stays visible')
})

test('a thinking block with text is still shown and counted as a step', () => {
  const entries = [user('q'), thinking('hm'), tool('Bash'), text('A'), result()]
  const map = turnActivity(entries, false)
  assert.equal(map.blocks[0].steps, 2)
  assert.equal(hasThinkingText(entries[1]), true)
})

test('a whitespace-only thinking block counts as empty', () => {
  assert.equal(hasThinkingText(thinking('  \n ')), false)
})

test('a thinking block still streaming with no text yet is shown and counted while the turn runs', () => {
  const entries = [user('q'), thinking('', { streaming: true })]
  const map = turnActivity(entries, true)
  assert.equal(hasThinkingText(entries[1]), true)
  assert.equal(map.blocks.length, 1)
  assert.equal(map.blocks[0].steps, 1)
  assert.equal(map.blocks[0].running, true)
})

test('once settled still empty, the block disappears: no fold block for it, the answer stays visible', () => {
  const entries = [user('q'), thinking(''), text('A'), result()]
  const map = turnActivity(entries, false)
  assert.equal(hasThinkingText(entries[1]), false)
  assert.equal(map.blocks.length, 0)
  assert.equal(map.memberOf.has(2), false)
})

test('other kinds have no thinking text', () => {
  assert.equal(hasThinkingText(text('A')), false)
  assert.equal(hasThinkingText(tool('Bash')), false)
})

test('plain text leaves out empty thinking blocks and keeps the ones with text', () => {
  const out = entriesToPlainText([user('q'), thinking(''), thinking('hm'), text('A')])
  assert.equal(out, '> q\n\n(thinking) hm\n\nA')
})

test('a block ending on an empty subagent thinking ends on its last shown entry', () => {
  const entries = [user('q'), tool('Agent'), { ...tool('Read'), sub: true }, thinking('', { sub: true }), text('A'), result()]
  const map = turnActivity(entries, false)
  assert.deepEqual(map.blocks.map((b) => b.members), [[1, 2]])
  assert.equal(map.memberOf.has(3), false, 'the hidden entry is in no block')
})

test('an engine turn whose only subagent entry is an empty thinking gets no block', () => {
  const entries = [user('q'), text('A'), result(), thinking('', { sub: true }), result()]
  assert.deepEqual(turnActivity(entries, false).blocks, [])
})

test('a subagent thinking still streaming stays in the block', () => {
  const entries = [user('q'), tool('Agent'), thinking('', { sub: true, streaming: true })]
  assert.deepEqual(turnActivity(entries, true).blocks.map((b) => b.members), [[1, 2]])
})
