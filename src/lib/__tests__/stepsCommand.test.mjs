import test from 'node:test'
import assert from 'node:assert/strict'
import { applyStepsCommand } from '../stepsCommand.ts'

const think = { kind: 'thinking', text: 'a' }
const entries = [{ kind: 'user' }, think, { kind: 'tool' }]

test('applyStepsCommand: expand opens every block and the thinking shown at the click', () => {
  const r = applyStepsCommand([3, 7], entries, true)
  assert.deepEqual(r.choice, { 3: true, 7: true })
  assert.equal(r.thinking.has(think), true)
})

test('applyStepsCommand: a turn that arrives after the click is not touched', () => {
  const r = applyStepsCommand([3], entries, true)
  assert.equal(7 in r.choice, false)
  assert.equal(r.thinking.has({ kind: 'thinking', text: 'later' }), false)
})

test('applyStepsCommand: fold closes every block shown and opens no thinking', () => {
  const r = applyStepsCommand([3, 7], entries, false)
  assert.deepEqual(r.choice, { 3: false, 7: false })
  assert.equal(r.thinking.has(think), false)
})
