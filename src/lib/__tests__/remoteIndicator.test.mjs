// Unit tests for lib/remoteIndicator.ts (sidebar Remote Control dot).
// Run: node --test src/lib/__tests__/remoteIndicator.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { remoteTone, isControlled, phoneControlled, shouldWatchRemote, REMOTE_FEATURE } from '../remoteIndicator.ts'

const base = {
  enabled: true,
  running: true,
  connected: true,
  reconnecting: false,
  session_authenticated: false,
}

test('disabled or unknown status hides the dot', () => {
  assert.equal(remoteTone(null), 'off')
  assert.equal(remoteTone({ ...base, enabled: false, session_authenticated: true }), 'off')
})

test('agent not running is an error', () => {
  assert.equal(remoteTone({ ...base, running: false, connected: false }), 'error')
})

test('relay connectivity', () => {
  assert.equal(remoteTone(base), 'online')
  assert.equal(remoteTone({ ...base, connected: false }), 'offline')
  assert.equal(remoteTone({ ...base, connected: false, reconnecting: true }), 'offline')
})

test('an attached controller shows as phone, even while the relay blips', () => {
  assert.equal(remoteTone({ ...base, session_authenticated: true }), 'phone')
  assert.equal(remoteTone({ ...base, connected: false, session_authenticated: true }), 'phone')
  assert.ok(isControlled('phone') && !isControlled('online'))
})

test('the phone row shows once the bound session is authenticated', () => {
  assert.equal(phoneControlled(null), false)
  assert.equal(phoneControlled(base), false)
  assert.equal(phoneControlled({ ...base, session_authenticated: true }), true)
})

test('the dot asks for the status only while the Remote control switch is on', () => {
  const remote = (enabled, effective, unavailable = false) => [{
    module: 'remote', enabled, locked: false, unavailable,
    props: [{
      id: REMOTE_FEATURE, stored: null, effective, locked: false, unavailable,
      default: true, degraded: [], reason_key: null,
    }],
  }]
  assert.equal(REMOTE_FEATURE, 'remote.remote_control')
  assert.equal(shouldWatchRemote(remote(true, true)), true)
  assert.equal(shouldWatchRemote(remote(true, false)), false)
  assert.equal(shouldWatchRemote(remote(false, false)), false)
  assert.equal(shouldWatchRemote(remote(false, false, true)), false)
  // Tree not loaded (or failed to) and a tree without the module: off.
  assert.equal(shouldWatchRemote([]), false)
  assert.equal(shouldWatchRemote([{ module: 'app', enabled: true, locked: false, unavailable: false, props: [] }]), false)
})
