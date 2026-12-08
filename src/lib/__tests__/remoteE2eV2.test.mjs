// E2E framing v2 (directional keys, authenticated counter, per-room nonce). The
// vector file is generated once in Rust (remote-e2e/examples/gen_v2_vectors.rs)
// and checked by remote-e2e/tests/v2_session_it.rs; here libsodium must agree.
// Run: node --test src/lib/__tests__/remoteE2eV2.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import sodium from 'libsodium-wrappers'
import { Session, deriveEffectivePsk, generateKeypair, keypairFromBytes, ready } from '../../remote/e2e/index.ts'
import { SessionV2 } from '../../remote/e2e/v2.ts'

const v = JSON.parse(readFileSync(new URL('../../../remote-e2e/vectors/v2_session.json', import.meta.url), 'utf8'))
const basic = JSON.parse(readFileSync(new URL('../../../remote-e2e/vectors/basic.json', import.meta.url), 'utf8'))
const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('')
const unhex = (s) => Uint8Array.from(s.match(/../g), (h) => parseInt(h, 16))
const enc = (s) => new TextEncoder().encode(s)
const dec = (b) => new TextDecoder().decode(b)
const b64 = (u) => sodium.to_base64(u, sodium.base64_variants.ORIGINAL)
const unb64 = (s) => sodium.from_base64(s, sodium.base64_variants.ORIGINAL)

function vectorSessions(nonceHex = v.room_nonce_hex) {
  const host = keypairFromBytes(unhex(v.host_pk_hex), unhex(v.host_sk_hex))
  const ctl = keypairFromBytes(unhex(v.controller_pk_hex), unhex(v.controller_sk_hex))
  const psk = unhex(v.psk_hex)
  return {
    h: SessionV2.derive('host', psk, host, ctl.publicKey, unhex(nonceHex)),
    c: SessionV2.derive('controller', psk, ctl, host.publicKey, unhex(nonceHex)),
  }
}

function freshPair(nonce = new Uint8Array(32).fill(1), psk = new Uint8Array(32).fill(7)) {
  const host = generateKeypair()
  const ctl = generateKeypair()
  return {
    host,
    ctl,
    h: SessionV2.derive('host', psk, host, ctl.publicKey, nonce),
    c: SessionV2.derive('controller', psk, ctl, host.publicKey, nonce),
  }
}

function flip(cipher, idx, value) {
  const f = unb64(cipher)
  f[idx] = value
  return b64(f)
}

test('the vector: both languages derive the same direction keys', async () => {
  await ready()
  const { h, c } = vectorSessions()
  assert.equal(hex(h.sendKeyBytes()), v.h2c_key_hex)
  assert.equal(hex(h.recvKeyBytes()), v.c2h_key_hex)
  assert.equal(hex(c.sendKeyBytes()), v.c2h_key_hex)
  assert.equal(hex(c.recvKeyBytes()), v.h2c_key_hex)
  assert.equal(hex(vectorSessions(v.other_room_nonce_hex).h.sendKeyBytes()), v.other_room_h2c_key_hex)
})

test('the vector: TS seals every frame byte-identical to Rust', async () => {
  await ready()
  for (const f of [...v.frames, v.negatives.stale_gap]) {
    const { h, c } = vectorSessions()
    const sender = (f.dir === 'h2c' ? h : c).withSendCounter(BigInt(f.counter))
    assert.equal(sender.sealWithNonce(enc(f.plaintext_utf8), unhex(f.nonce_hex)), f.cipher_b64, `${f.dir} ${f.counter}`)
  }
})

test("the vector: each side opens the other side's frames in order", async () => {
  await ready()
  const { h, c } = vectorSessions()
  for (const f of v.frames) assert.equal(dec((f.dir === 'h2c' ? c : h).open(f.cipher_b64)), f.plaintext_utf8)
})

test('the vector: replay, stale gap, reflection, altered counter, other room and v1 are rejected', async () => {
  await ready()
  const { h, c } = vectorSessions()
  const h2c = v.frames.filter((f) => f.dir === 'h2c')
  c.open(h2c[0].cipher_b64)
  c.open(h2c[1].cipher_b64)
  assert.throws(() => c.open(h2c[0].cipher_b64), /replayed/)
  c.open(h2c[2].cipher_b64)
  assert.throws(() => c.open(v.negatives.stale_gap.cipher_b64), /replayed/)
  assert.throws(() => h.open(h2c[0].cipher_b64), /sealed by this side/)
  assert.throws(() => h.open(v.negatives.altered_counter_b64), /authentication failed/)
  assert.throws(() => h.open(v.negatives.other_room_c2h_b64), /authentication failed/)
  assert.throws(() => h.open(basic.cipher_b64), /unsupported e2e version: 1/)
})

test('basic.json still round-trips through the v1 Session', async () => {
  await ready()
  const a = keypairFromBytes(unhex(basic.pk_a_hex), unhex(basic.sk_a_hex))
  const b = keypairFromBytes(unhex(basic.pk_b_hex), unhex(basic.sk_b_hex))
  const sb = Session.derive(unhex(basic.psk_hex), b, a.publicKey)
  assert.equal(dec(sb.open(basic.cipher_b64)), basic.plaintext_utf8)
})

test('a replayed frame is rejected and the next fresh frame still opens, both ways', async () => {
  await ready()
  const { h, c } = freshPair()
  const cmd = c.seal(enc('cmd'))
  assert.equal(dec(h.open(cmd)), 'cmd')
  assert.throws(() => h.open(cmd), /replayed/)
  assert.equal(dec(h.open(c.seal(enc('next')))), 'next')
  const out = h.seal(enc('out'))
  assert.equal(dec(c.open(out)), 'out')
  assert.throws(() => c.open(out), /replayed/)
  assert.equal(dec(c.open(h.seal(enc('more')))), 'more')
})

test('after counter 5 an older genuine counter 3 is rejected and a gap to 7 is accepted', async () => {
  await ready()
  const { h, c } = freshPair()
  const three = h.withSendCounter(3n).seal(enc('3'))
  const five = h.withSendCounter(5n).seal(enc('5'))
  const seven = h.withSendCounter(7n).seal(enc('7'))
  c.open(five)
  assert.throws(() => c.open(three), /replayed/)
  assert.equal(dec(c.open(seven)), '7')
})

test('a frame fed back to its author does not open', async () => {
  await ready()
  const { h, c } = freshPair()
  assert.throws(() => h.open(h.seal(enc('ack'))), /sealed by this side/)
  assert.throws(() => c.open(c.seal(enc('cmd'))), /sealed by this side/)
  assert.throws(() => h.open(flip(h.seal(enc('ack')), 1, 0x02)), /authentication failed/)
})

test('altering a header byte fails, and the failures do not move the window', async () => {
  await ready()
  const { h, c } = freshPair()
  const good = c.seal(enc('cmd'))
  assert.throws(() => h.open(flip(good, 0, 0x01)), /unsupported e2e version: 1/)
  assert.throws(() => h.open(flip(good, 9, 0x05)), /authentication failed/)
  assert.throws(() => h.open(flip(good, 2, 0x01)), /authentication failed/)
  assert.throws(() => h.open(flip(good, 1, 0x07)), /malformed/)
  assert.equal(dec(h.open(good)), 'cmd')
})

test('the send counter stops at the maximum instead of wrapping', async () => {
  await ready()
  const { h, c } = freshPair()
  const last = h.withSendCounter(0xffff_ffff_ffff_fffen).seal(enc('last'))
  assert.throws(() => h.seal(enc('over')), /send counter exhausted/)
  assert.equal(dec(c.open(last)), 'last')
  const f = unb64(last)
  assert.equal(new DataView(f.buffer, f.byteOffset).getBigUint64(2, false), 0xffff_ffff_ffff_fffen, 'no precision lost')
})

test('a new room (new nonce, new controller key) restarts the counters and rejects old frames both ways', async () => {
  await ready()
  const r1 = freshPair(new Uint8Array(32).fill(1))
  const r1Cmd = r1.c.seal(enc('cmd'))
  const r1Out = r1.h.seal(enc('out'))
  const psk = new Uint8Array(32).fill(7)
  const ctl2 = generateKeypair()
  const n2 = new Uint8Array(32).fill(2)
  const h2 = SessionV2.derive('host', psk, r1.host, ctl2.publicKey, n2)
  const c2 = SessionV2.derive('controller', psk, ctl2, r1.host.publicKey, n2)
  assert.throws(() => h2.open(r1Cmd), /authentication failed/)
  assert.throws(() => c2.open(r1Out), /authentication failed/)
  const first = c2.seal(enc('first'))
  assert.equal(new DataView(unb64(first).buffer).getBigUint64(2, false), 0n)
  assert.equal(dec(h2.open(first)), 'first')
})

test('an altered room nonce leaves no common key', async () => {
  await ready()
  const host = generateKeypair()
  const ctl = generateKeypair()
  const psk = new Uint8Array(32).fill(7)
  const h = SessionV2.derive('host', psk, host, ctl.publicKey, new Uint8Array(32).fill(1))
  const c = SessionV2.derive('controller', psk, ctl, host.publicKey, new Uint8Array(32).fill(9))
  assert.throws(() => h.open(c.seal(enc('cmd'))), /authentication failed/)
  assert.throws(() => c.open(h.seal(enc('out'))), /authentication failed/)
})

test('a wrong OTP then the right one on the same room: only the right psk opens on the Host', async () => {
  await ready()
  const link = 'ab'.repeat(32)
  const host = generateKeypair()
  const ctl = generateKeypair()
  const nonce = new Uint8Array(32).fill(4)
  const hostSide = SessionV2.derive('host', deriveEffectivePsk(link, '123456'), host, ctl.publicKey, nonce)
  const wrong = SessionV2.derive('controller', deriveEffectivePsk(link, '000000'), ctl, host.publicKey, nonce)
  const right = SessionV2.derive('controller', deriveEffectivePsk(link, '123456'), ctl, host.publicKey, nonce)
  assert.throws(() => hostSide.open(wrong.seal(enc('gate'))), /authentication failed/)
  assert.equal(dec(hostSide.open(right.seal(enc('gate')))), 'gate')
})
