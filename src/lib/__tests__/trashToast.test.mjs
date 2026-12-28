// Unit tests for lib/trashToast.ts (the "Moved to the Trash · Undo" toast).
// Run: node --test src/lib/__tests__/trashToast.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { UNDO_TOAST_MS } from '../undoToast.ts'
import { createTrashToast } from '../trashToast.ts'

// A `t` that echoes its key and params, so the tests see what was asked for.
const t = (key, params) => (params ? `${key} ${JSON.stringify(params)}` : key)

function setup() {
  const calls = { success: [], error: [] }
  const toast = {
    success: (message, duration, action) => calls.success.push({ message, duration, action }),
    error: (message, _duration, _action, detail) => calls.error.push({ message, detail }),
  }
  return { calls, ...createTrashToast({ toast, t }) }
}

const tick = () => new Promise((resolve) => setImmediate(resolve))

test('moving one item shows its name for 6 s with an Undo button', async () => {
  const { calls, movedToTrash } = setup()
  let ran = 0
  movedToTrash('Release notes', async () => { ran += 1 })
  assert.equal(calls.success.length, 1)
  assert.equal(calls.success[0].message, 'trash.toast.moved {"name":"Release notes"}')
  assert.equal(calls.success[0].duration, UNDO_TOAST_MS)
  assert.equal(calls.success[0].action.label, 'run.archive.undo')
  calls.success[0].action.run()
  await tick()
  assert.equal(ran, 1)
  assert.deepEqual(calls.error, [])
})

test('moving many items shows their count', () => {
  const { calls, movedToTrashMany } = setup()
  movedToTrashMany(3, async () => {})
  assert.equal(calls.success[0].message, 'trash.toast.movedMany {"count":3}')
  assert.equal(calls.success[0].duration, UNDO_TOAST_MS)
})

test('an undo blocked by a taken name shows the translated error', async () => {
  const { calls, movedToTrash } = setup()
  movedToTrash('Terse', () =>
    Promise.reject("trash_name_taken: 'Terse' is already used by an item that is not in the Trash. Rename or delete that one, then restore again."),
  )
  calls.success[0].action.run()
  await tick()
  assert.deepEqual(calls.error, [{ message: 'common.undoFailed', detail: 'errors.trashNameTaken {"name":"Terse"}' }])
})

test('any other undo error shows as it came', async () => {
  const { calls, movedToTrashMany } = setup()
  movedToTrashMany(2, () => Promise.reject('database is locked'))
  calls.success[0].action.run()
  await tick()
  assert.deepEqual(calls.error, [{ message: 'common.undoFailed', detail: 'database is locked' }])
})
