// Unit tests for lib/liveLogStale.ts (CO-27: result cards written into the
// file of a conductor that exited show when it is opened again).
// Run: node --test src/lib/__tests__/liveLogStale.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'

const { markLiveLogStale, showsLiveSession } = await import('../liveLogStale.ts')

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
