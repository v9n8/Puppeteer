// Unit tests for lib/repoTrash.ts (removing a repo from the project screen).
// Run: node --test src/lib/__tests__/repoTrash.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { trashRepo } from '../repoTrash.ts'

function setup({ removeFails = false, restoreFails = false } = {}) {
  const calls = []
  const toasts = []
  const deps = {
    remove: async (id) => {
      calls.push(`remove ${id}`)
      if (removeFails) throw new Error('database is locked')
    },
    restore: async (id) => {
      calls.push(`restore ${id}`)
      if (restoreFails) throw "trash_project_in_trash: 'shop' is in the Trash."
    },
    reload: async () => { calls.push('reload') },
    movedToTrash: (name, undo) => {
      calls.push(`toast ${name}`)
      toasts.push({ name, undo })
    },
  }
  return { calls, toasts, deps }
}

const repo = { id: 'r1', name: 'api' }

test('a remove moves the repo, reloads the list, then shows the toast with its name', async () => {
  const { calls, toasts, deps } = setup()
  await trashRepo(deps, repo)
  assert.deepEqual(calls, ['remove r1', 'reload', 'toast api'])
  assert.equal(toasts.length, 1)
})

test('Undo restores the repo, then reloads the list', async () => {
  const { calls, toasts, deps } = setup()
  await trashRepo(deps, repo)
  calls.length = 0
  await toasts[0].undo()
  assert.deepEqual(calls, ['restore r1', 'reload'])
})

test('a failed Undo throws, so the toast shows the error, and does not reload', async () => {
  const { calls, toasts, deps } = setup({ restoreFails: true })
  await trashRepo(deps, repo)
  calls.length = 0
  await assert.rejects(toasts[0].undo(), (e) => String(e).startsWith('trash_project_in_trash:'))
  assert.deepEqual(calls, ['restore r1'])
})

test('a failed remove shows no toast and the error reaches the caller', async () => {
  const { calls, toasts, deps } = setup({ removeFails: true })
  await assert.rejects(trashRepo(deps, repo), /database is locked/)
  assert.deepEqual(calls, ['remove r1'])
  assert.equal(toasts.length, 0)
})
