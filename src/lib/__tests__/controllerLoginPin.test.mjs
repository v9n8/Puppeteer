// Unit tests for the controller's pinning of the Host login identity
// (controller/loginOffer.ts, controller/loginPinStore.ts, controller/login.ts).
// Run: node --test src/lib/__tests__/controllerLoginPin.test.mjs
import { test, beforeEach } from 'node:test'
import assert from 'node:assert/strict'
import sodium from 'libsodium-wrappers'
import { deriveEffectivePsk, deriveSession, generateKeypair, hostFingerprint, loginOfferMessage, ready } from '../../remote/e2e/index.ts'
import { LOGIN_LINK_SECRET, stretchPassword } from '../remoteLogin.ts'
import { checkLoginOffer } from '../../controller/loginOffer.ts'
import { MAX_PINS, loadPin, parsePin, savePin, savePinFrom } from '../../controller/loginPinStore.ts'
import { LoginError, loginWithPassword } from '../../controller/login.ts'
import * as tokenStore from '../../controller/sessionTokenStore.ts'

class MemoryStorage {
  #m = new Map()
  getItem(k) { return this.#m.has(k) ? this.#m.get(k) : null }
  setItem(k, v) { this.#m.set(k, String(v)) }
  removeItem(k) { this.#m.delete(k) }
}

beforeEach(() => {
  globalThis.localStorage = new MemoryStorage()
})

const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('')
const RELAY = 'wss://relay.example.com/ws'
const CODE = 'puppeteer-login-v1/mac-mini'
const SALT = Uint8Array.from({ length: 16 }, (_, i) => i)

/** A Host with login identity `seed`: makes signed offers. */
function host(seed = 1) {
  const id = sodium.crypto_sign_seed_keypair(new Uint8Array(32).fill(seed))
  const pin = { login_code: CODE, public: hex(id.publicKey), fingerprint: hostFingerprint(id.publicKey) }
  const offer = (eph = generateKeypair(), { salt = SALT, code = CODE, signed = true } = {}) => {
    const o = { kind: 'hs_offer', host_pub: hex(eph.publicKey), host_fingerprint: hostFingerprint(eph.publicKey) }
    if (salt) o.login_salt = hex(salt)
    if (signed) {
      const sig = sodium.crypto_sign_detached(loginOfferMessage(code, eph.publicKey, salt ?? undefined), id.privateKey)
      o.login_identity = { public: pin.public, fingerprint: pin.fingerprint, sig: hex(sig) }
    }
    return { o, eph }
  }
  return { id, pin, offer }
}

test('without a pin a signed offer passes and reports its identity', async () => {
  await ready()
  const h = host()
  const r = checkLoginOffer(h.offer().o, CODE, null)
  assert.ok(r && !('error' in r))
  assert.deepEqual(r.identity, h.pin)
  assert.deepEqual(r.salt, SALT)
})

test('a pinned controller refuses an offer from another identity', async () => {
  await ready()
  assert.deepEqual(checkLoginOffer(host(2).offer().o, CODE, host(1).pin), { error: 'host_mismatch' })
})

test('a pinned controller refuses an identity whose key does not hash to its fingerprint', async () => {
  await ready()
  const h = host(1)
  const { o } = h.offer()
  o.login_identity.public = host(2).pin.public
  assert.deepEqual(checkLoginOffer(o, CODE, h.pin), { error: 'host_mismatch' })
  // A forged label that matches the pin over a different key is caught too.
  const other = host(2).offer().o
  other.login_identity.fingerprint = h.pin.fingerprint
  assert.deepEqual(checkLoginOffer(other, CODE, h.pin), { error: 'host_mismatch' })
})

test('a pinned controller refuses an offer with no identity (downgrade)', async () => {
  await ready()
  const h = host()
  assert.deepEqual(checkLoginOffer(h.offer(undefined, { signed: false }).o, CODE, h.pin), { error: 'host_mismatch' })
})

test('a signature over another code, key or salt is refused even without a pin', async () => {
  await ready()
  const h = host()
  assert.deepEqual(checkLoginOffer(h.offer(undefined, { code: 'puppeteer-login-v1' }).o, CODE, null), { error: 'host_mismatch' })
  const { o } = h.offer()
  o.login_salt = hex(new Uint8Array(16).fill(9))
  assert.deepEqual(checkLoginOffer(o, CODE, null), { error: 'host_mismatch' }, 'a swapped salt')
  const swapped = h.offer().o
  const eph = generateKeypair()
  swapped.host_pub = hex(eph.publicKey)
  swapped.host_fingerprint = hostFingerprint(eph.publicKey)
  assert.deepEqual(checkLoginOffer(swapped, CODE, null), { error: 'host_mismatch' }, 'a swapped eph key')
})

test('an offer with no salt is refused as outdated', async () => {
  await ready()
  const eph = generateKeypair()
  const bare = { kind: 'hs_offer', host_pub: hex(eph.publicKey), host_fingerprint: hostFingerprint(eph.publicKey) }
  assert.deepEqual(checkLoginOffer(bare, CODE, null), { error: 'host_outdated' })
  // A salt-era Host from before identities still logs in, unpinned.
  const r = checkLoginOffer({ ...bare, login_salt: hex(SALT) }, CODE, null)
  assert.ok(r && !('error' in r) && r.identity === null)
  // Pin checks come first.
  assert.deepEqual(checkLoginOffer(bare, CODE, host().pin), { error: 'host_mismatch' })
  assert.equal(checkLoginOffer({ kind: 'hs_offer' }, CODE, null), null, 'malformed: ignored')
})

test('pins are kept per relay host and login code, and replaced by a newer one', async () => {
  await ready()
  const [a, b] = [host(1).pin, host(2).pin]
  assert.equal(loadPin(RELAY, CODE), null)
  savePin(RELAY, a)
  assert.deepEqual(loadPin('https://RELAY.example.com/controller.html', CODE), a, 'same relay host, other URL form')
  assert.equal(loadPin('wss://other.example.com/ws', CODE), null)
  assert.equal(loadPin(RELAY, 'puppeteer-login-v1'), null)
  savePinFrom(RELAY, { kind: 'session_token', token: 't', login_identity: b })
  assert.deepEqual(loadPin(RELAY, CODE), b, 'a fresh link + OTP pairing replaces a stale pin')
  savePinFrom(RELAY, { kind: 'session_token', token: 't' })
  assert.deepEqual(loadPin(RELAY, CODE), b, 'an older Host (no field) leaves the pin')
  assert.equal(parsePin({ ...a, login_code: 'other' }), null)
  assert.equal(parsePin({ ...a, public: 'zz' }), null)
})

test('at most MAX_PINS pins are kept, oldest dropped first', async () => {
  await ready()
  const p = host().pin
  for (let i = 0; i <= MAX_PINS; i += 1) {
    savePin(`wss://r${i}.example.com/ws`, p)
    await new Promise((r) => setTimeout(r, 1))
  }
  assert.equal(loadPin('wss://r0.example.com/ws', CODE), null)
  assert.deepEqual(loadPin(`wss://r${MAX_PINS}.example.com/ws`, CODE), p)
})

// ---- loginWithPassword against a fake relay ----

class FakeWS {
  static OPEN = 1
  static last = null
  static created = null
  readyState = 1
  sent = []
  constructor(url) {
    this.url = url
    FakeWS.last = this
    FakeWS.created?.(this)
  }
  send(data) { this.sent.push(JSON.parse(data)) }
  close() { this.readyState = 3 }
  deliver(env) { this.onmessage?.({ data: JSON.stringify(env) }) }
}
globalThis.WebSocket = FakeWS

function startLogin(password) {
  const opened = new Promise((r) => { FakeWS.created = r })
  const result = loginWithPassword(password, { relayUrl: RELAY, device: 'mac-mini' })
  return { result, opened }
}

const b64 = (s) => Buffer.from(s, 'utf8').toString('base64')

test('a pinned controller sends nothing past join to a foreign offer', async () => {
  await ready()
  savePin(RELAY, host(1).pin)
  const { result, opened } = startLogin('correct horse battery')
  const ws = await opened
  ws.onopen()
  ws.deliver({ t: 'room_ready', room_id: 'rm_1' })
  ws.deliver({ t: 'control', room_id: 'rm_1', cipher: b64(JSON.stringify(host(2).offer().o)) })
  await assert.rejects(result, (e) => e instanceof LoginError && e.code === 'host_mismatch')
  assert.deepEqual(ws.sent.map((f) => f.t), ['join'], 'no hs_answer, no cmd')
})

test('an offer without a salt sends nothing past join', async () => {
  await ready()
  const { result, opened } = startLogin('correct horse battery')
  const ws = await opened
  ws.onopen()
  ws.deliver({ t: 'room_ready', room_id: 'rm_1' })
  const eph = generateKeypair()
  ws.deliver({ t: 'control', room_id: 'rm_1', cipher: b64(JSON.stringify({ kind: 'hs_offer', host_pub: hex(eph.publicKey), host_fingerprint: hostFingerprint(eph.publicKey) })) })
  await assert.rejects(result, (e) => e instanceof LoginError && e.code === 'host_outdated')
  assert.deepEqual(ws.sent.map((f) => f.t), ['join'])
})

/** Drive a full login against Host `h`; the grant carries `grantPin`. */
async function grantedLogin(h, grantPin) {
  const password = 'correct horse battery'
  const { o, eph } = h.offer()
  const { result, opened } = startLogin(password)
  const ws = await opened
  ws.onopen()
  ws.deliver({ t: 'room_ready', room_id: 'rm_1' })
  ws.deliver({ t: 'control', room_id: 'rm_1', cipher: b64(JSON.stringify(o)) })
  const answer = JSON.parse(Buffer.from(ws.sent[1].cipher, 'base64').toString('utf8'))
  assert.equal(answer.kind, 'hs_answer')
  // The Host opens the proof frame with the salted PSK, then grants.
  while (!ws.sent.some((f) => f.t === 'cmd')) await new Promise((r) => setTimeout(r, 10))
  const ctrlPub = Uint8Array.from(Buffer.from(answer.controller_pub, 'hex'))
  const psk = deriveEffectivePsk(LOGIN_LINK_SECRET, await stretchPassword(password, SALT))
  const hostSession = deriveSession(psk, eph, ctrlPub)
  hostSession.open(ws.sent.find((f) => f.t === 'cmd').cipher)
  const grant = { kind: 'login_granted', host_fingerprint: 'f'.repeat(64), rendezvous_code: 'c', run_id: 'r', link_secret: 'l'.repeat(64), token: 't', login_identity: grantPin }
  ws.deliver({ t: 'stream', room_id: 'rm_1', cipher: hostSession.seal(new TextEncoder().encode(JSON.stringify(grant))) })
  return result
}

test('a successful login stores the granted pin, which outlives the session token', async () => {
  await ready()
  const h = host(1)
  const granted = await grantedLogin(h, h.pin)
  assert.equal(granted.token, 't')
  assert.deepEqual(loadPin(RELAY, CODE), h.pin)
  tokenStore.clear()
  assert.deepEqual(loadPin(RELAY, CODE), h.pin, 'signing out keeps the pin')
})

test('a grant cannot plant a pin for another login code or another identity', async () => {
  await ready()
  const h = host(1)
  // Another device's code on the same relay: the grant still signs in, but no pin is kept for it.
  const other = { ...h.pin, login_code: 'puppeteer-login-v1/office' }
  assert.equal((await grantedLogin(h, other)).token, 't')
  assert.equal(loadPin(RELAY, 'puppeteer-login-v1/office'), null)
  assert.equal(loadPin(RELAY, CODE), null)
  // A key other than the one that signed this offer.
  await grantedLogin(h, host(2).pin)
  assert.equal(loadPin(RELAY, CODE), null)
})
