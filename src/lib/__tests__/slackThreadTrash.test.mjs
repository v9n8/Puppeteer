// Unit tests for lib/slackThreadTrash.ts (deleting threads = moving them to the Trash).
// Run: node --test src/lib/__tests__/slackThreadTrash.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { trashThreads } from '../slackThreadTrash.ts'

function setup({ removeFails = false } = {}) {
  const calls = { removed: [], restored: [], one: [], many: [] }
  const deps = {
    remove: async (ids) => {
      if (removeFails) throw new Error('internal: db locked')
      calls.removed.push(ids)
    },
    restore: async (id) => calls.restored.push(id),
    movedToTrash: (name, undo) => calls.one.push({ name, undo }),
    movedToTrashMany: (count, undo) => calls.many.push({ count, undo }),
  }
  return { calls, deps }
}

test('one thread: removed, then the toast names it and its Undo restores it', async () => {
  const { calls, deps } = setup()
  await trashThreads([{ id: 't1', name: 'Deploy failed' }], deps)
  assert.deepEqual(calls.removed, [['t1']])
  assert.equal(calls.one.length, 1)
  assert.equal(calls.one[0].name, 'Deploy failed')
  assert.equal(calls.many.length, 0)
  assert.deepEqual(calls.restored, [])
  await calls.one[0].undo()
  assert.deepEqual(calls.restored, ['t1'])
})

test('many threads: one toast with the count; Undo restores each in order', async () => {
  const { calls, deps } = setup()
  await trashThreads([{ id: 'a', name: 'A' }, { id: 'b', name: 'B' }, { id: 'c', name: 'C' }], deps)
  assert.deepEqual(calls.removed, [['a', 'b', 'c']])
  assert.equal(calls.one.length, 0)
  assert.equal(calls.many.length, 1)
  assert.equal(calls.many[0].count, 3)
  await calls.many[0].undo()
  assert.deepEqual(calls.restored, ['a', 'b', 'c'])
})

test('a failed delete shows no toast and rethrows', async () => {
  const { calls, deps } = setup({ removeFails: true })
  await assert.rejects(trashThreads([{ id: 't1', name: 'X' }], deps), /db locked/)
  assert.equal(calls.one.length + calls.many.length, 0)
})

test('nothing to delete does nothing', async () => {
  const { calls, deps } = setup()
  await trashThreads([], deps)
  assert.deepEqual(calls, { removed: [], restored: [], one: [], many: [] })
})
