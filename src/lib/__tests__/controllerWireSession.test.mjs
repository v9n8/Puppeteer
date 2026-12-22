// The Controller's E2E version choice (controller/wireSession.ts), the gate
// refusal text (controller/gateRefusal.ts) and their wiring in connection.ts,
// the web App.vue and the desktop remote window.
// Run: node --test src/lib/__tests__/controllerWireSession.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import sodium from 'libsodium-wrappers'
import { Session, deriveEffectivePsk, generateKeypair, ready } from '../../remote/e2e/index.ts'
import { SessionV2 } from '../../remote/e2e/v2.ts'
import { deriveWireSession, offerRoomNonce } from '../../controller/wireSession.ts'
import { HANDSHAKE_ALTERED_ERROR, HOST_DESKTOP_OFF_ERROR, gateRefusalError } from '../../controller/gateRefusal.ts'
import { parseStreamPayload, toHex } from '../../controller/protocol.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const vector = JSON.parse(read('../../../remote-e2e/vectors/v2_session.json'))
const locale = (lang) => JSON.parse(read(`../../i18n/locales/${lang}/controller.json`))
const enc = (s) => new TextEncoder().encode(s)
const dec = (b) => new TextDecoder().decode(b)
const versionByte = (cipher) => sodium.from_base64(cipher, sodium.base64_variants.ORIGINAL)[0]
const LINK = 'cd'.repeat(32)

/** A Host (static key pair) and a Controller (fresh key pair), as in one room. */
function room() {
  return { host: generateKeypair(), ctl: generateKeypair(), nonce: sodium.randombytes_buf(32) }
}

function offer(host, nonce) {
  const o = { kind: 'hs_offer', host_pub: toHex(host.publicKey), host_fingerprint: 'ab'.repeat(32) }
  return nonce ? { ...o, room_nonce: toHex(nonce) } : o
}

test('an offer with a room nonce negotiates v2 and every frame is version 2, both ways', async () => {
  await ready()
  const { host, ctl, nonce } = room()
  const n = offerRoomNonce(offer(host, nonce))
  assert.deepEqual(n, nonce)
  const psk = deriveEffectivePsk(LINK, 'token')
  const c = deriveWireSession(host.publicKey, psk, ctl, n)
  assert.ok(c instanceof SessionV2)
  const h = SessionV2.derive('host', psk, host, ctl.publicKey, nonce)
  const gate = c.seal(enc('{"action":"request_history"}'))
  assert.equal(versionByte(gate), 0x02)
  assert.equal(dec(h.open(gate)), '{"action":"request_history"}')
  for (const kind of ['session_token', 'auth_result', 'command_ack']) {
    const f = h.seal(enc(`{"kind":"${kind}"}`))
    assert.equal(versionByte(f), 0x02)
    assert.equal(JSON.parse(dec(c.open(f))).kind, kind)
  }
})

test('an offer without a room nonce (older Host) stays on v1 exactly as before', async () => {
  await ready()
  const { host, ctl } = room()
  assert.equal(offerRoomNonce(offer(host, null)), null)
  const psk = deriveEffectivePsk(LINK, '123456')
  const c = deriveWireSession(host.publicKey, psk, ctl, null)
  assert.ok(c instanceof Session)
  const gate = c.seal(enc('{}'))
  assert.equal(versionByte(gate), 0x01)
  assert.equal(dec(Session.derive(psk, host, ctl.publicKey).open(gate)), '{}')
})

test('a malformed room nonce is treated as absent', () => {
  assert.equal(offerRoomNonce({ room_nonce: 'ab'.repeat(31) }), null)
  assert.equal(offerRoomNonce({ room_nonce: 'zz'.repeat(32) }), null)
  assert.equal(offerRoomNonce({ room_nonce: 7 }), null)
  assert.equal(offerRoomNonce(null), null)
  assert.equal(offerRoomNonce('room_nonce'), null)
})

test('the outdated-controller refusal parses as auth_result{ok:false} with its reason', () => {
  const payload = parseStreamPayload(JSON.parse(vector.outdated_refusal_json))
  assert.equal(payload.kind, 'auth_result')
  assert.equal(payload.ok, false)
  assert.match(payload.reason, /This controller is outdated/)
  // On v2 a refusal is shown as sent; failAuth puts it in lastError.
  assert.equal(gateRefusalError(true, payload.reason), payload.reason)
  assert.equal(gateRefusalError(true), 'Authentication failed — please try again.')
})

test('a stripped advertisement: the v1 refusal opens, and the Controller shows the tamper error', async () => {
  await ready()
  const { host, ctl } = room()
  const n = offerRoomNonce(offer(host, null))
  const psk = deriveEffectivePsk(LINK, 'token')
  const c = deriveWireSession(host.publicKey, psk, ctl, n)
  const refusal = Session.derive(psk, host, ctl.publicKey).seal(enc(vector.outdated_refusal_json))
  const payload = parseStreamPayload(JSON.parse(dec(c.open(refusal))))
  assert.equal(payload.ok, false)
  assert.equal(gateRefusalError(n !== null, payload.reason), HANDSHAKE_ALTERED_ERROR)
  assert.notEqual(gateRefusalError(n !== null, payload.reason), payload.reason)
})

test('a new room restarts at counter 0 and the previous room\'s frames are rejected both ways', async () => {
  await ready()
  const r1 = room()
  const psk = deriveEffectivePsk(LINK, 'token')
  const c1 = deriveWireSession(r1.host.publicKey, psk, r1.ctl, r1.nonce)
  const h1 = SessionV2.derive('host', psk, r1.host, r1.ctl.publicKey, r1.nonce)
  const oldCmd = c1.seal(enc('cmd'))
  const oldOut = h1.seal(enc('out'))
  // Reconnect: same Host key pair, fresh Controller key pair and fresh nonce.
  const ctl2 = generateKeypair()
  const n2 = sodium.randombytes_buf(32)
  const c2 = deriveWireSession(r1.host.publicKey, psk, ctl2, n2)
  const h2 = SessionV2.derive('host', psk, r1.host, ctl2.publicKey, n2)
  assert.throws(() => h2.open(oldCmd))
  assert.throws(() => c2.open(oldOut))
  const first = c2.seal(enc('first'))
  const raw = sodium.from_base64(first, sodium.base64_variants.ORIGINAL)
  assert.equal(new DataView(raw.buffer, raw.byteOffset).getBigUint64(2, false), 0n)
  assert.equal(dec(h2.open(first)), 'first')
})

test('a wrong code then the right one on the same room: only the second gate opens', async () => {
  await ready()
  const { host, ctl, nonce } = room()
  const h = SessionV2.derive('host', deriveEffectivePsk(LINK, '424242'), host, ctl.publicKey, nonce)
  const wrong = deriveWireSession(host.publicKey, deriveEffectivePsk(LINK, '111111'), ctl, nonce)
  const right = deriveWireSession(host.publicKey, deriveEffectivePsk(LINK, '424242'), ctl, nonce)
  assert.throws(() => h.open(wrong.seal(enc('gate'))))
  assert.equal(dec(h.open(right.seal(enc('gate')))), 'gate')
})

test('connection.ts negotiates from the offer and routes a refusal through gateRefusalError', () => {
  const src = read('../../controller/connection.ts')
  assert.match(src, /this\.roomNonce = offerRoomNonce\(offerJson\)/)
  assert.match(src, /deriveWireSession\(this\.hostPub, psk, this\.myKeypair, this\.roomNonce\)/)
  assert.match(src, /if \(!payload\.ok\) this\.onGateRefused\(payload\.reason\)/)
  assert.match(src, /this\.failAuth\(gateRefusalError\(this\.roomNonce !== null, reason\), this\.roomNonce === null\)/)
  // The tamper case keeps the stored token; the remote window never clears it.
  assert.match(src, /if \(!this\.opts\.ipc && !keepToken\) tokenStore\.clear\(\)/)
  // A fresh socket forgets the last room's nonce.
  assert.match(src, /this\.myKeypair = null\n\s+this\.roomNonce = null/)
  // An exhausted send counter ends the room instead of sending out of order.
  assert.match(src, /cipher = this\.session\.seal\(plaintext\)\n\s+\} catch \{[\s\S]{0,80}this\.restart\('Session lost — reconnecting…'\)/)
})

test('the desktop remote window uses the same connection, so it negotiates v2 too', () => {
  const src = read('../ipc/remote.ts')
  assert.match(src, /import\('@\/controller\/connection'\)/)
  assert.match(src, /new ControllerConnection\(link, \{ mode: 'session', token \}, onPayload, \{\n\s+ipc: true,/)
  assert.match(src, /watch\(src\.lastError, \(v\) => \(state\.lastError\.value = v\)/)
})

test('both surfaces map the tamper sentinel to the translated label (en + vi)', () => {
  const app = read('../../controller/App.vue')
  assert.match(app, /v === HANDSHAKE_ALTERED_ERROR \? t\('controller\.session\.handshakeAltered'\) : v/)
  const desk = read('../../composables/useRemoteDesktopLink.ts')
  assert.match(desk, /lastError\.value === HANDSHAKE_ALTERED_ERROR\) return t\('controller\.session\.handshakeAltered'\)/)
  assert.match(desk, /from '@\/controller\/gateRefusal'/)
  for (const lang of ['en', 'vi']) {
    const text = locale(lang).session.handshakeAltered
    assert.ok(text && /relay/.test(text), `${lang} has the label`)
    assert.doesNotMatch(text, /outdated|lỗi thời/i)
  }
  assert.doesNotMatch(read('../../controller/gateRefusal.ts'), /^import /m, 'no imports: keeps libsodium out of the main bundle')
})

test('a host with Remote Desktop off: its refusal reaches the desktop banner, without "Sign in again"', () => {
  assert.equal(HOST_DESKTOP_OFF_ERROR, 'remote_desktop_off')
  assert.equal(gateRefusalError(true, HOST_DESKTOP_OFF_ERROR), HOST_DESKTOP_OFF_ERROR)
  assert.match(read('../../../src-tauri/src/remote/ipc.rs'), /REFUSED_DESKTOP_OFF: &str = "remote_desktop_off"/)
  const desk = read('../../composables/useRemoteDesktopLink.ts')
  assert.match(desk, /lastError\.value === HOST_DESKTOP_OFF_ERROR\)/)
  assert.match(desk, /if \(hostOff\.value\) return t\('remote\.desktop\.banner\.hostOff'\)/)
  // A token that still works must not be cleared by "Sign in again".
  assert.match(desk, /needsSignIn = computed\(\(\) => !hostOff\.value && /)
  for (const lang of ['en', 'vi']) {
    const remote = JSON.parse(read(`../../i18n/locales/${lang}/remote.json`))
    assert.ok(remote.desktop.banner.hostOff, `${lang} has the banner text`)
  }
})
