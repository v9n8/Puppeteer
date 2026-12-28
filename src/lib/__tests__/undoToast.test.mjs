// Unit tests for lib/undoToast.ts (the shared "done · Undo" toast).
// Run: node --test src/lib/__tests__/undoToast.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { UNDO_TOAST_MS, createUndoable } from '../undoToast.ts'

function setup() {
  const calls = { success: [], error: [] }
  const toast = {
    success: (message, duration, action) => calls.success.push({ message, duration, action }),
    error: (message, _duration, _action, detail) => calls.error.push({ message, detail }),
  }
  return { calls, undoable: createUndoable({ toast, t: (key) => `<${key}>` }) }
}

const tick = () => new Promise((resolve) => setImmediate(resolve))

test('shows a success toast for 6 s with a translated Undo button', () => {
  const { calls, undoable } = setup()
  undoable('Run pinned', async () => {})
  assert.equal(UNDO_TOAST_MS, 6000)
  assert.equal(calls.success.length, 1)
  assert.equal(calls.success[0].message, 'Run pinned')
  assert.equal(calls.success[0].duration, 6000)
  assert.equal(calls.success[0].action.label, '<run.archive.undo>')
})

test('pressing Undo runs the undo once and shows no error when it succeeds', async () => {
  const { calls, undoable } = setup()
  let ran = 0
  undoable('x', async () => { ran += 1 })
  assert.equal(ran, 0)
  calls.success[0].action.run()
  await tick()
  assert.equal(ran, 1)
  assert.deepEqual(calls.error, [])
})

test('a failing undo shows one error toast, the error as its detail line', async () => {
  const { calls, undoable } = setup()
  undoable('x', async () => { throw new Error('gone from the Trash') })
  calls.success[0].action.run()
  await tick()
  assert.deepEqual(calls.error, [{ message: '<common.undoFailed>', detail: 'Error: gone from the Trash' }])
})
