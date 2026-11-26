// Unit tests for lib/remoteLogin.ts — must match src-tauri/src/remote/login.rs.
// Run: node --test src/lib/__tests__/remoteLogin.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  DEVICE_ALIAS_RE,
  LOGIN_LINK_SECRET,
  loginCodeFor,
  loginSaltOf,
  relayWsUrl,
  sameOriginRelayUrl,
  stretchPassword,
} from '../remoteLogin.ts'
import { deriveEffectivePsk, ready } from '../../remote/e2e/index.ts'

const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('')

test('stretchPassword is PBKDF2-HMAC-SHA256 with the shared salt and rounds', async () => {
  assert.equal(
    await stretchPassword('puppeteer-test-password'),
    '4742cc3995acb3e89da012f58575f21c7d356d2d6b441cde621207bc570d8877',
  )
})

test('login PSK matches the Rust host vector', async () => {
  await ready()
  const psk = deriveEffectivePsk(LOGIN_LINK_SECRET, await stretchPassword('puppeteer-test-password'))
  assert.equal(hex(psk), '95db3565ad5fad0b134b257f669773234d2750ebe9ed3350bc4c5f5715f2286b')
})

test('a Host salt changes the stretch; no salt is the legacy shared one', async () => {
  const salt = Uint8Array.from({ length: 16 }, (_, i) => i)
  assert.equal(
    await stretchPassword('puppeteer-test-password', salt),
    'f95b047c175b14f0beebd8c2f36ed965506c8f4088e682a04b0b9d62e537c83c',
  )
  assert.equal(
    await stretchPassword('puppeteer-test-password', undefined),
    await stretchPassword('puppeteer-test-password'),
  )
})

test('salted login PSK matches the Rust host vector', async () => {
  await ready()
  const salt = Uint8Array.from({ length: 16 }, (_, i) => i)
  const psk = deriveEffectivePsk(LOGIN_LINK_SECRET, await stretchPassword('puppeteer-test-password', salt))
  assert.equal(hex(psk), '6b04d027b5077a399a663c8ef5fe8d0dc1ee221fbc94f3feb179ca900a313a09')
})

test('loginSaltOf reads the Host salt of a login offer', () => {
  const key = 'ab'.repeat(32)
  const offer = { kind: 'hs_offer', host_pub: key, host_fingerprint: key }
  assert.equal(loginSaltOf(offer), undefined, 'no salt (older Host): legacy salt')
  assert.deepEqual(loginSaltOf({ ...offer, login_salt: '000102030405060708090a0b0c0d0e0F' }), Uint8Array.from({ length: 16 }, (_, i) => i))
  for (const login_salt of ['zz'.repeat(16), '00'.repeat(15), '00'.repeat(17), 16, null]) {
    assert.equal(loginSaltOf({ ...offer, login_salt }), null, String(login_salt))
  }
  assert.equal(loginSaltOf(null), null)
})

test('sameOriginRelayUrl follows the page scheme', () => {
  assert.equal(sameOriginRelayUrl({ protocol: 'https:', host: 'relay.example.com' }), 'wss://relay.example.com/ws')
  assert.equal(sameOriginRelayUrl({ protocol: 'http:', host: 'localhost:8080' }), 'ws://localhost:8080/ws')
})

test('loginCodeFor mirrors login::login_code', () => {
  assert.equal(loginCodeFor(), 'puppeteer-login-v1')
  assert.equal(loginCodeFor(''), 'puppeteer-login-v1')
  assert.equal(loginCodeFor('  '), 'puppeteer-login-v1')
  assert.equal(loginCodeFor('mac-mini'), 'puppeteer-login-v1/mac-mini')
})

test('DEVICE_ALIAS_RE mirrors login::valid_alias', () => {
  assert.ok(DEVICE_ALIAS_RE.test(''))
  assert.ok(DEVICE_ALIAS_RE.test('mac-mini-2'))
  assert.ok(DEVICE_ALIAS_RE.test('a'.repeat(32)))
  assert.ok(!DEVICE_ALIAS_RE.test('a'.repeat(33)))
  assert.ok(!DEVICE_ALIAS_RE.test('Mac'))
  assert.ok(!DEVICE_ALIAS_RE.test('mac/mini'))
})

test('relayWsUrl keeps ws(s) URLs and maps http(s) to the /ws endpoint', () => {
  assert.equal(relayWsUrl('wss://relay.example.com/ws'), 'wss://relay.example.com/ws')
  assert.equal(relayWsUrl('ws://localhost:8080/ws'), 'ws://localhost:8080/ws')
  assert.equal(relayWsUrl('https://relay.example.com'), 'wss://relay.example.com/ws')
  assert.equal(relayWsUrl('http://localhost:8080/'), 'ws://localhost:8080/ws')
  assert.equal(relayWsUrl(''), null)
  assert.equal(relayWsUrl('not a url'), null)
})
