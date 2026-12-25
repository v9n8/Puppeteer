// Unit tests for lib/noteTrash.ts (the Undo of a note delete).
// Run: node --test src/lib/__tests__/noteTrash.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { restoreNotes } from '../noteTrash.ts'

test('restores every note of the delete through restore_item', async () => {
  const calls = []
  await restoreNotes(async (cmd, args) => calls.push([cmd, args]), ['n1', 'n2'])
  assert.deepEqual(calls, [
    ['restore_item', { kind: 'note', id: 'n1' }],
    ['restore_item', { kind: 'note', id: 'n2' }],
  ])
})

test('a refused restore reaches the caller (the toast shows it)', async () => {
  const err = "trash_name_taken: 'x' is already used"
  await assert.rejects(
    restoreNotes(async (_cmd, args) => { if (args.id === 'n2') throw err }, ['n1', 'n2']),
    (e) => e === err,
  )
})
