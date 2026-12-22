// Unit tests for lib/runRestore.ts (Undo of "move to Trash").
// Run: node --test src/lib/__tests__/runRestore.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { restoreRuns } from '../runRestore.ts'

function setup({ loaded = 'A', failIds = [] } = {}) {
  const log = { restored: [], refetched: [], unread: 0 }
  const deps = {
    restore: async (id) => {
      if (failIds.includes(id)) throw new Error(`gone: ${id}`)
      log.restored.push(id)
    },
    loadedProjectId: () => loaded,
    refetchRuns: async (p) => { log.refetched.push(p) },
    reloadUnread: async () => { log.unread += 1 },
  }
  return { log, deps }
}

test('a run of another Project than the loaded one does not swap the runs store', async () => {
  const { log, deps } = setup({ loaded: 'A' })
  const res = await restoreRuns([{ id: 'r1', projectId: 'B' }], deps)
  assert.deepEqual(log.restored, ['r1'])
  assert.deepEqual(log.refetched, [])
  assert.equal(log.unread, 1)
  assert.deepEqual(res.restored, ['r1'])
})

test('a run of the loaded Project re-reads that Project', async () => {
  const { log, deps } = setup({ loaded: 'A' })
  await restoreRuns([{ id: 'r1', projectId: 'A' }], deps)
  assert.deepEqual(log.refetched, ['A'])
})

test('nothing loaded: no re-read of runs', async () => {
  const { log, deps } = setup({ loaded: null })
  await restoreRuns([{ id: 'r1', projectId: 'A' }], deps)
  assert.deepEqual(log.refetched, [])
})

test('bulk: every run is restored first, then one refresh', async () => {
  const { log, deps } = setup({ loaded: 'A' })
  const res = await restoreRuns(
    [{ id: 'r1', projectId: 'A' }, { id: 'r2', projectId: 'B' }, { id: 'r3', projectId: 'A' }],
    deps,
  )
  assert.deepEqual(log.restored, ['r1', 'r2', 'r3'])
  assert.deepEqual(log.refetched, ['A'])
  assert.equal(log.unread, 1)
  assert.equal(res.failed, 0)
})

test('a failing run is counted and does not stop the rest', async () => {
  const { log, deps } = setup({ loaded: 'A', failIds: ['r2'] })
  const res = await restoreRuns(
    [{ id: 'r1', projectId: 'A' }, { id: 'r2', projectId: 'A' }, { id: 'r3', projectId: 'A' }],
    deps,
  )
  assert.deepEqual(res.restored, ['r1', 'r3'])
  assert.equal(res.failed, 1)
  assert.match(String(res.firstError), /gone: r2/)
  assert.deepEqual(log.refetched, ['A'])
})

test('all failed: no refresh at all', async () => {
  const { log, deps } = setup({ failIds: ['r1'] })
  const res = await restoreRuns([{ id: 'r1', projectId: 'A' }], deps)
  assert.equal(res.failed, 1)
  assert.deepEqual(log.refetched, [])
  assert.equal(log.unread, 0)
})

test('restore ok but the refresh throws: still counted as restored', async () => {
  const { log, deps } = setup({ loaded: 'A' })
  deps.refetchRuns = async () => { throw new Error('list_runs failed') }
  const warn = console.warn
  console.warn = () => {}
  try {
    const res = await restoreRuns([{ id: 'r1', projectId: 'A' }], deps)
    assert.deepEqual(res.restored, ['r1'])
    assert.equal(res.failed, 0)
  } finally {
    console.warn = warn
  }
  assert.deepEqual(log.restored, ['r1'])
})
