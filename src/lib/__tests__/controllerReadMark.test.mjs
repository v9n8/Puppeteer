// Unit tests for controller/readMark.ts (FX-22): the phone tells the Host it
// showed the end of a turn, so the run is read there, as in a window. A page
// iOS froze runs no code, so it can never claim a turn nobody saw.
// Run: node --test src/lib/__tests__/controllerReadMark.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { readMarkCmd } from '../../controller/readMark.ts'

const done = (run_id = 'r1') => ({ kind: 'done', run_id, status: 'done', end_reason: null })
const host = ['data', 'push', 'read_mark']

test('the end of the run on screen, while visible, is reported read', () => {
  assert.deepEqual(readMarkCmd(done(), 'r1', true, host), { kind: 'cmd', action: 'mark_run_read', run_id: 'r1' })
})

test('nothing when nobody can be looking at it', () => {
  assert.equal(readMarkCmd(done(), 'r1', false, host), null, 'screen locked / app in the background')
  assert.equal(readMarkCmd(done('r2'), 'r1', true, host), null, 'another run is on screen')
  assert.equal(readMarkCmd(done(), null, true, host), null, 'the browser, the Inbox or a draft')
  assert.equal(readMarkCmd({ kind: 'attention', run_id: 'r1' }, 'r1', true, host), null)
})

test('an older Host, which would refuse the action, is never asked', () => {
  assert.equal(readMarkCmd(done(), 'r1', true, ['data', 'push']), null)
  assert.equal(readMarkCmd(done(), 'r1', true, null), null)
})

test('the app reports every payload it gets', () => {
  const src = readFileSync(new URL('../../controller/App.vue', import.meta.url), 'utf8')
  const cb = src.slice(src.indexOf('new ControllerConnection(link.value, secret, (p) => {'))
  const body = cb.slice(0, cb.indexOf('\n  })\n'))
  assert.match(body, /const mark = readMarkCmd\(p, store\.state\.activeRunId, document\.visibilityState === 'visible', c\.state\.hostFeatures\.value\)\n\s+if \(mark\) c\.sendCommand\(mark\)/)
})
