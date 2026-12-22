// Unit tests for lib/liveLogStale.ts (CO-27: result cards written into the
// file of a conductor that exited show when it is opened again).
// Run: node --test src/lib/__tests__/liveLogStale.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'

const { installLiveLogStaleWatch, markLiveLogStale, showsLiveSession } = await import('../liveLogStale.ts')

// Stands in for Tauri's `listen`: hands back the handler to fire by hand.
function fakeListen() {
  const handlers = {}
  const on = (event, handler) => {
    handlers[event] = handler
    return Promise.resolve(() => {})
  }
  return { on, fire: (event, payload) => handlers[event]({ payload }) }
}

test('a finished run whose file changed while another run was viewed opens from its file', () => {
  assert.equal(showsLiveSession({ status: 'done' }, false, 'stale-c'), true, 'unchanged: the live copy, no flash')
  markLiveLogStale('stale-c')
  assert.equal(showsLiveSession({ status: 'done' }, false, 'stale-c'), false)
  assert.equal(showsLiveSession({ status: 'done' }, false, 'stale-other'), true, 'only that run')
})

test('a running session keeps its live view, marked or forced', () => {
  markLiveLogStale('stale-live')
  assert.equal(showsLiveSession({ status: 'running' }, false, 'stale-live'), true)
  assert.equal(showsLiveSession({ status: 'running' }, true, 'stale-live'), true)
})

test('a forced reload reads a finished run from its file; no session means the file', () => {
  assert.equal(showsLiveSession({ status: 'failed' }, true, 'stale-forced'), false)
  assert.equal(showsLiveSession(undefined, false, 'stale-none'), false)
})

test('a run of any project is marked, whether or not its session view is open', () => {
  const { on, fire } = fakeListen()
  installLiveLogStaleWatch(on)
  fire('sessions:changed', { project_id: 'project-b', run_id: 'stale-elsewhere' })
  assert.equal(showsLiveSession({ status: 'done' }, false, 'stale-elsewhere'), false)
  fire('sessions:changed', { project_id: 'project-b' })
  fire('sessions:changed', undefined)
})

test('one read from the file uses the mark up: later opens show the live copy again', () => {
  markLiveLogStale('stale-once')
  assert.equal(showsLiveSession({ status: 'done' }, false, 'stale-once'), false, 'read from the file')
  assert.equal(showsLiveSession({ status: 'done' }, false, 'stale-once'), true)
  markLiveLogStale('stale-forced-once')
  assert.equal(showsLiveSession({ status: 'done' }, true, 'stale-forced-once'), false)
  assert.equal(showsLiveSession({ status: 'done' }, false, 'stale-forced-once'), true, 'the forced read took it too')
})

test('a running session keeps its mark for when it has finished', () => {
  markLiveLogStale('stale-running')
  assert.equal(showsLiveSession({ status: 'running' }, false, 'stale-running'), true)
  assert.equal(showsLiveSession({ status: 'done' }, false, 'stale-running'), false)
})

test('the view reloading the run it shows before the watch marks it leaves no mark behind', async () => {
  // Both listeners of one sessions:changed, the view's first.
  assert.equal(showsLiveSession({ status: 'done' }, true, 'stale-viewed'), false, 'the forced reload reads the file')
  markLiveLogStale('stale-viewed')
  await Promise.resolve()
  assert.equal(showsLiveSession({ status: 'done' }, false, 'stale-viewed'), true, 'the next open shows the live copy')
})

test('a session whose transcript was released opens from its file; a revived one shows live', () => {
  assert.equal(showsLiveSession({ status: 'done', entriesDropped: true }, false, 'dropped'), false)
  assert.equal(showsLiveSession({ status: 'done', entriesDropped: false }, false, 'dropped'), true)
  assert.equal(showsLiveSession({ status: 'running', entriesDropped: false }, false, 'revived'), true)
})
