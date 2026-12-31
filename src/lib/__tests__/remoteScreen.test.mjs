// Unit tests for lib/remoteScreen.ts (which state the Remote control screen shows).
// Run: node --test src/lib/__tests__/remoteScreen.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  controlledRunId, hasLivePairing, isConfigured, relayHost, remoteChip, remoteScreen, remoteTabFromQuery, remoteTabQuery,
} from '../remoteScreen.ts'

const NOW = 1_800_000_000
const base = {
  relay_url: 'wss://relay.example.com/ws',
  has_auth_token: true,
  enabled: true,
  session_authenticated: false,
  session_idle_expires_at: null,
}
const screen = (status, setupStep = null) => remoteScreen({ status, setupStep, nowSecs: NOW })

test('no status yet: loading, never the intro (also while a setup step is set)', () => {
  assert.deepEqual(screen(null), { screen: 'loading', paused: false })
  assert.deepEqual(screen(null, 2), { screen: 'loading', paused: false })
})

test('no relay URL or no saved token: intro', () => {
  assert.deepEqual(screen({ ...base, relay_url: '' }), { screen: 'intro', paused: false })
  assert.deepEqual(screen({ ...base, relay_url: '   ' }), { screen: 'intro', paused: false })
  assert.deepEqual(screen({ ...base, has_auth_token: false }), { screen: 'intro', paused: false })
  // Off does not make the intro "paused": nothing is set up to pause.
  assert.deepEqual(screen({ ...base, relay_url: '', enabled: false }), { screen: 'intro', paused: false })
  assert.equal(isConfigured({ ...base, relay_url: ' ' }), false)
  assert.equal(isConfigured(base), true)
})

test('a setup step wins over every other state, never paused', () => {
  for (const step of [1, 2, 3]) {
    assert.deepEqual(screen({ ...base, relay_url: '' }, step), { screen: 'setup', paused: false })
    assert.deepEqual(screen(base, step), { screen: 'setup', paused: false })
    assert.deepEqual(screen({ ...base, session_authenticated: true, enabled: false }, step), { screen: 'setup', paused: false })
  }
})

test('configured, no phone: pair', () => {
  assert.deepEqual(screen(base), { screen: 'pair', paused: false })
})

test('a signed-in phone or a future idle expiry: active', () => {
  assert.deepEqual(screen({ ...base, session_authenticated: true }), { screen: 'active', paused: false })
  assert.deepEqual(screen({ ...base, session_idle_expires_at: NOW + 60 }), { screen: 'active', paused: false })
  // Signed in now counts even with a stale expiry.
  assert.deepEqual(screen({ ...base, session_authenticated: true, session_idle_expires_at: NOW - 1 }), { screen: 'active', paused: false })
})

test('an idle expiry now or in the past is not a paired phone (the agent drops it on its next start)', () => {
  for (const at of [NOW, NOW - 1, 0, -5]) {
    assert.deepEqual(screen({ ...base, session_idle_expires_at: at }), { screen: 'pair', paused: false }, String(at))
    assert.equal(hasLivePairing({ ...base, session_idle_expires_at: at }, NOW), false, String(at))
  }
  assert.equal(hasLivePairing({ ...base, session_idle_expires_at: Number.MAX_SAFE_INTEGER }, NOW), true)
})

test('switched off while configured: pair / active, paused', () => {
  assert.deepEqual(screen({ ...base, enabled: false }), { screen: 'pair', paused: true })
  assert.deepEqual(screen({ ...base, enabled: false, session_idle_expires_at: NOW + 60 }), { screen: 'active', paused: true })
})

test('remoteChip: a text key per tone, colour only as a second cue', () => {
  assert.deepEqual(remoteChip('off', false), { key: 'remote.page.chip.paused', tone: 'neutral' })
  assert.deepEqual(remoteChip('error', false), { key: 'remote.page.chip.notRunning', tone: 'error' })
  assert.deepEqual(remoteChip('offline', false), { key: 'remote.page.chip.connecting', tone: 'warning' })
  assert.deepEqual(remoteChip('offline', true), { key: 'remote.page.chip.relayLost', tone: 'warning' })
  assert.deepEqual(remoteChip('online', false), { key: 'remote.page.chip.connected', tone: 'success' })
  assert.deepEqual(remoteChip('phone', true), { key: 'remote.page.chip.phone', tone: 'success' })
  assert.deepEqual(remoteChip('nope', false), { key: 'remote.page.chip.paused', tone: 'neutral' })
})

test('every chip key exists in en and vi', () => {
  const keys = new Set()
  for (const tone of ['off', 'error', 'offline', 'online', 'phone']) {
    for (const r of [true, false]) keys.add(remoteChip(tone, r).key)
  }
  for (const lang of ['en', 'vi']) {
    const remote = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/remote.json`, import.meta.url), 'utf8'))
    for (const key of keys) {
      const value = key.split('.').slice(1).reduce((o, k) => o?.[k], remote)
      assert.ok(typeof value === 'string' && value.trim(), `${lang}: ${key}`)
    }
  }
})

test('the tab comes from ?tab=, anything unknown is Overview', () => {
  assert.equal(remoteTabFromQuery('activity'), 'activity')
  assert.equal(remoteTabFromQuery('settings'), 'settings')
  for (const v of ['nope', undefined, null, ['settings'], 'Settings', '']) assert.equal(remoteTabFromQuery(v), 'overview', String(v))
  assert.deepEqual(remoteTabQuery('overview'), {})
  assert.deepEqual(remoteTabQuery('activity'), { tab: 'activity' })
  assert.deepEqual(remoteTabQuery('settings'), { tab: 'settings' })
})

test('controlledRunId: the run the phone looks at, else the one the link was made for', () => {
  assert.equal(controlledRunId({ focus_run_id: 'f', bound_run_id: 'b' }), 'f')
  assert.equal(controlledRunId({ focus_run_id: null, bound_run_id: 'b' }), 'b')
  assert.equal(controlledRunId({ focus_run_id: null, bound_run_id: null }), null)
})

test('relayHost: host and port only, never throws, never the credentials', () => {
  assert.equal(relayHost('wss://a.b:8443/ws'), 'a.b:8443')
  assert.equal(relayHost('wss://relay.example.com/ws'), 'relay.example.com')
  assert.equal(relayHost('wss://[::1]:9/ws'), '[::1]:9')
  assert.equal(relayHost('wss://user:pw@h.example/ws'), 'h.example')
  assert.equal(relayHost('  not a url  '), 'not a url')
  assert.equal(relayHost(''), '')
  assert.equal(relayHost('   '), '')
})
