// Unit tests for lib/bookmarkToggle.ts (toggle one bookmark; removing one can be undone).
// Run: node --test src/lib/__tests__/bookmarkToggle.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { toggleBookmarkAt } from '../bookmarkToggle.ts'

const existing = {
  id: 'bm-1',
  run_id: 'run-1',
  log_offset: 420,
  side: 'answer',
  label: 'Fix the build',
  created_at: '2026-12-25T10:00:00Z',
}
const target = { runId: 'run-1', offset: 420, side: 'answer', label: 'Fix the build' }

function setup({ removeFails = false } = {}) {
  const calls = { add: [], remove: [], undoable: [], reload: 0 }
  const deps = {
    add: async (...args) => { calls.add.push(args) },
    remove: async (id) => {
      if (removeFails) throw new Error('db locked')
      calls.remove.push(id)
    },
    undoable: (message, undo) => calls.undoable.push({ message, undo }),
    t: (key) => `<${key}>`,
    reload: async () => { calls.reload += 1 },
  }
  return { calls, deps }
}

test('removing a bookmark shows one Undo toast; Undo adds the same bookmark back and reloads', async () => {
  const { calls, deps } = setup()
  await toggleBookmarkAt(deps, existing, target)
  assert.deepEqual(calls.remove, ['bm-1'])
  assert.equal(calls.add.length, 0)
  assert.equal(calls.undoable.length, 1)
  assert.equal(calls.undoable[0].message, '<run.bookmarks.removed>')

  await calls.undoable[0].undo()
  assert.deepEqual(calls.add, [['run-1', 420, 'answer', 'Fix the build']])
  assert.equal(calls.reload, 1)
})

test('adding a bookmark shows no toast', async () => {
  const { calls, deps } = setup()
  await toggleBookmarkAt(deps, undefined, { ...target, side: 'question' })
  assert.deepEqual(calls.add, [['run-1', 420, 'question', 'Fix the build']])
  assert.equal(calls.remove.length, 0)
  assert.equal(calls.undoable.length, 0)
})

test('a failed remove rejects and shows no Undo toast', async () => {
  const { calls, deps } = setup({ removeFails: true })
  await assert.rejects(toggleBookmarkAt(deps, existing, target), /db locked/)
  assert.equal(calls.undoable.length, 0)
})
