// Unit tests for lib/remoteSetup.ts (Remote control setup: relay check decision,
// required fields, this computer's name, master password length).
// Run: node --test src/lib/__tests__/remoteSetup.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { relayCheckLine } from '../relayCheck.ts'
import { backendErrorText } from '../backendError.ts'
import {
  MIN_MASTER_PASSWORD_LEN, masterPasswordError, normalizeAlias, relayDecision, relayErrorDecision, relayErrorField, relayFieldsError,
  saveComputerName, setupBack,
} from '../remoteSetup.ts'

const t = (key, p) => `${key.split('.').pop()}|${JSON.stringify(p)}`
const base = { reachable: true, connect_ms: 42, token: 'accepted', error_code: null, error: null, reply_wait_secs: 10 }

test('relay check: accepted goes on, rejected and unreachable stop, the rest may go on anyway', () => {
  const cases = [
    [{ ...base, reachable: false, connect_ms: null, token: 'not_checked', error: 'HTTP 404' }, 'block', 'url'],
    [base, 'next', 'url'],
    [{ ...base, error: 'odd detail' }, 'next', 'url'],
    // A refused token is the token's fault: the message goes under the token field.
    [{ ...base, token: 'rejected', error_code: 'auth_failed' }, 'block', 'token'],
    [{ ...base, token: 'no_reply' }, 'override', 'url'],
    [{ ...base, token: 'no_reply', error: 'closed' }, 'override', 'url'],
    [{ ...base, token: 'not_checked' }, 'override', 'url'],
    // Contradictory: not reachable wins.
    [{ ...base, reachable: false, token: 'accepted' }, 'block', 'url'],
    [{ ...base, reachable: false, token: 'rejected' }, 'block', 'url'],
    // A result a newer backend may send: shown with "Continue anyway", never a silent go.
    [{ ...base, token: 'something_new' }, 'override', 'url'],
  ]
  for (const [r, go, field] of cases) {
    const d = relayDecision(r, t)
    assert.equal(d.go, go, JSON.stringify(r))
    assert.equal(d.field, field, JSON.stringify(r))
    assert.equal(d.line, relayCheckLine(r, t), JSON.stringify(r))
  }
})

test('a check that throws blocks with a readable line', () => {
  const coded = relayErrorDecision('remote_feature_off: Remote control is off', t)
  assert.deepEqual(coded, { go: 'block', line: backendErrorText('remote_feature_off: Remote control is off', t), field: 'url' })
  // An Error object reads by its message, not as "Error: …".
  assert.deepEqual(relayErrorDecision(new Error('remote_relay_url_insecure: ws'), t), {
    go: 'block', line: backendErrorText('remote_relay_url_insecure: ws', t), field: 'url',
  })
  // A missing token is shown under the token field.
  assert.deepEqual(relayErrorDecision(new Error('remote_auth_token_missing: relay auth token is not set'), t), {
    go: 'block', line: backendErrorText('remote_auth_token_missing: relay auth token is not set', t), field: 'token',
  })
  assert.deepEqual(relayErrorDecision('bad url', t), { go: 'block', line: 'bad url', field: 'url' })
  for (const e of [null, undefined, new Error(''), {}, '  ']) {
    const d = relayErrorDecision(e, t)
    assert.equal(d.go, 'block')
    assert.equal(d.field, 'url')
    assert.equal(d.line, 'checkFailed|undefined', String(e))
  }
})

test('a save error goes under the field it is about', () => {
  assert.equal(relayErrorField('remote_auth_token_missing: relay auth token is not set'), 'token')
  assert.equal(relayErrorField(new Error('remote_auth_token_missing: x')), 'token')
  for (const e of ['remote_relay_url_missing: x', 'remote_relay_url_insecure: x', 'remote_feature_off: x', 'boom', null, {}]) {
    assert.equal(relayErrorField(e), 'url', String(e))
  }
})

test('required fields come before any call: URL first, token unless one is saved', () => {
  assert.equal(relayFieldsError('', 'x', false), 'urlRequired')
  assert.equal(relayFieldsError('   ', 'x', true), 'urlRequired')
  assert.equal(relayFieldsError('', '', false), 'urlRequired')
  assert.equal(relayFieldsError('wss://a/ws', '', false), 'tokenRequired')
  assert.equal(relayFieldsError('wss://a/ws', '   ', false), 'tokenRequired')
  assert.equal(relayFieldsError('wss://a/ws', '', true), null)
  assert.equal(relayFieldsError('wss://a/ws', 'tok', false), null)
})

test('the setup texts the decision uses exist in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const remote = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/remote.json`, import.meta.url), 'utf8'))
    for (const k of ['urlRequired', 'tokenRequired', 'checkFailed', 'continueAnyway']) {
      assert.ok(remote.setup?.relay?.[k]?.trim(), `${lang}: remote.setup.relay.${k}`)
    }
  }
})

test('normalizeAlias: trimmed, lower-cased, letters digits and "-" up to 32', () => {
  assert.deepEqual(normalizeAlias(' Mac-Mini '), { ok: true, alias: 'mac-mini' })
  assert.deepEqual(normalizeAlias(''), { ok: true, alias: '' })
  assert.deepEqual(normalizeAlias('a'.repeat(32)), { ok: true, alias: 'a'.repeat(32) })
  for (const bad of ['a'.repeat(33), 'bad name!', 'mac mini', 'máy']) assert.deepEqual(normalizeAlias(bad), { ok: false }, bad)
})

function fakeStore(fail = null) {
  const calls = []
  return {
    calls,
    async setDeviceAlias(alias) {
      calls.push(alias)
      if (fail) throw fail
    },
  }
}

test('saving the name needs no relay: one alias call and nothing else', async () => {
  const store = fakeStore()
  assert.equal(await saveComputerName(store, ' Mac-Mini ', null), 'saved')
  assert.deepEqual(store.calls, ['mac-mini'])
  assert.deepEqual(Object.keys(store), ['calls', 'setDeviceAlias'])
})

test('saving the name: unchanged and invalid make no call, empty clears a saved one', async () => {
  const store = fakeStore()
  assert.equal(await saveComputerName(store, 'mac-mini', 'mac-mini'), 'unchanged')
  assert.equal(await saveComputerName(store, '', null), 'unchanged')
  assert.equal(await saveComputerName(store, 'bad name!', null), 'invalid')
  assert.deepEqual(store.calls, [])
  assert.equal(await saveComputerName(store, '', 'mac-mini'), 'saved')
  assert.deepEqual(store.calls, [''])
})

test('saving the name: a store failure reaches the caller', async () => {
  const store = fakeStore(new Error('remote_feature_off: off'))
  await assert.rejects(saveComputerName(store, 'mac-mini', null), /remote_feature_off/)
})

test('master password: empty means none, otherwise at least 12 characters like Rust chars()', () => {
  assert.equal(MIN_MASTER_PASSWORD_LEN, 12)
  assert.equal(masterPasswordError(''), null)
  assert.equal(masterPasswordError('    '), null)
  assert.equal(masterPasswordError('a'.repeat(11)), 'tooShort')
  assert.equal(masterPasswordError('a'.repeat(12)), null)
  // 12 emoji = 24 UTF-16 units but 12 characters.
  assert.equal(masterPasswordError('😀'.repeat(12)), null)
  assert.equal(masterPasswordError('😀'.repeat(11)), 'tooShort')
  // e + combining accent = 2 characters each.
  assert.equal(masterPasswordError('e\u0301'.repeat(6)), null)
  assert.equal(masterPasswordError('e\u0301'.repeat(5) + 'e'), 'tooShort')
})

test('master password length: the same minimum as the backend', () => {
  const rust = readFileSync(new URL('../../../src-tauri/src/secrets.rs', import.meta.url), 'utf8')
  const found = [...rust.matchAll(/\bconst\s+MIN_MASTER_PASSWORD_LEN\s*:\s*usize\s*=\s*(\d+)\s*;/g)]
  assert.equal(found.length, 1, 'MIN_MASTER_PASSWORD_LEN must be declared once in secrets.rs')
  assert.equal(Number(found[0][1]), MIN_MASTER_PASSWORD_LEN)
})

test('Back: step 1 leaves setup, later steps go one back', () => {
  assert.equal(setupBack(1), null)
  assert.equal(setupBack(2), 1)
  assert.equal(setupBack(3), 2)
})
