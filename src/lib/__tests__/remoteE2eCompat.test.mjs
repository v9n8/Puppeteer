// Pins the controller's E2E crypto to the libsodium-wrappers 0.8.4 impl it replaced.
// The vector files were generated with libsodium before the switch to @noble/* (see each
// file's `_note`); remote-e2e/tests/libsodium_compat.rs checks the same files with dryoc.
// Run: node --test src/lib/__tests__/remoteE2eCompat.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ed25519, x25519 } from '@noble/curves/ed25519.js'
import {
  E2eError,
  Session,
  deriveEffectivePsk,
  hostFingerprint,
  keypairFromBytes,
  ready,
  verifyDetached,
} from '../../remote/e2e/index.ts'
import { fromBase64, toBase64 } from '../../remote/e2e/primitives.ts'
import { SessionV2 } from '../../remote/e2e/v2.ts'

const load = (name) => JSON.parse(readFileSync(new URL(`../../../remote-e2e/vectors/${name}`, import.meta.url), 'utf8'))
const v1 = load('libsodium_compat.json')
const v2 = load('libsodium_compat_v2.json')
const ed = load('libsodium_compat_ed25519.json')
const hex = (b) => Buffer.from(b).toString('hex')
const unhex = (s) => Uint8Array.from(Buffer.from(s, 'hex'))
const kp = (i) => keypairFromBytes(unhex(v1.keypairs[i].pk), unhex(v1.keypairs[i].sk))
const degenerate = { name: 'E2eError', message: 'x25519 shared secret is degenerate' }

/** Asserts an open result against a vector case: plaintext hex or the exact error message. */
function assertOpen(open, c) {
  if (c.error) {
    assert.throws(open, (e) => e instanceof E2eError && e.message === c.error, `${c.id}: expected ${c.error}`)
  } else {
    assert.equal(hex(open()), c.plaintext_hex, c.id)
  }
}

test('ready() still resolves for callers that await it', async () => {
  assert.equal(await ready(), undefined)
})

test('X25519: sk → pk and raw DH match libsodium', () => {
  for (const k of v1.keypairs) assert.equal(hex(x25519.getPublicKey(unhex(k.sk))), k.pk, k.sk)
  for (const d of v1.dh) assert.equal(hex(x25519.getSharedSecret(unhex(d.sk), unhex(d.pk))), d.dh, `${d.sk} x ${d.pk}`)
})

test('a low-order peer key is degenerate in v1 and v2', () => {
  assert.ok(v1.weak_peer_keys.length >= 14)
  for (const pk of v1.weak_peer_keys) {
    assert.throws(() => Session.derive(new Uint8Array([1]), kp(0), unhex(pk)), degenerate, pk)
    for (const role of ['host', 'controller']) {
      assert.throws(() => SessionV2.derive(role, new Uint8Array([1]), kp(0), unhex(pk), new Uint8Array(32)), degenerate, pk)
    }
  }
})

test('v1 session keys match libsodium for every psk length, from both roles', () => {
  for (const s of v1.sessions) {
    const derive = (a, b) => Session.derive(unhex(s.psk_hex), kp(a), kp(b).publicKey)
    if (s.error) {
      assert.throws(() => derive(s.a, s.b), `psk of ${s.psk_hex.length / 2} bytes`)
      continue
    }
    assert.equal(hex(derive(s.a, s.b).keyBytes()), s.key_hex)
    assert.equal(hex(derive(s.b, s.a).keyBytes()), s.key_hex)
  }
})

test('v1 seal is byte-identical and the peer opens it', () => {
  const psk = unhex(v1.sessions[0].psk_hex)
  const sealer = Session.derive(psk, kp(0), kp(1).publicKey)
  const opener = Session.derive(psk, kp(1), kp(0).publicKey)
  for (const s of v1.seals) {
    assert.equal(sealer.sealWithNonce(unhex(s.plaintext_hex), unhex(s.nonce_hex)), s.cipher_b64)
    assert.equal(hex(opener.open(s.cipher_b64)), s.plaintext_hex)
  }
})

test('v1 open: strict base64, frame and tag checks give libsodium-era errors', () => {
  const psk = unhex(v1.sessions[0].psk_hex)
  const opener = Session.derive(psk, kp(1), kp(0).publicKey)
  for (const c of v1.open_cases) assertOpen(() => opener.open(c.cipher_b64), c)
})

test('fingerprints and effective psk (pairing OTP, stored token, password login) are unchanged', () => {
  for (const f of v1.fingerprints) assert.equal(hostFingerprint(unhex(f.pk)), f.fp)
  for (const p of v1.effective_psk) {
    if (p.error) assert.throws(() => deriveEffectivePsk(p.link, p.secret2), `link of ${p.link.length} bytes`)
    else assert.equal(hex(deriveEffectivePsk(p.link, p.secret2)), p.psk_hex, `${p.link.length}-byte link`)
  }
})

function v2Session(set, role) {
  const host = keypairFromBytes(unhex(set.host_pk), unhex(set.host_sk))
  const ctl = keypairFromBytes(unhex(set.controller_pk), unhex(set.controller_sk))
  const [mine, theirs] = role === 'host' ? [host, ctl] : [ctl, host]
  return SessionV2.derive(role, unhex(set.psk_hex), mine, theirs.publicKey, unhex(set.room_nonce_hex))
}

test('v2 direction keys match libsodium', () => {
  for (const set of v2.sets) {
    const h = v2Session(set, 'host')
    const c = v2Session(set, 'controller')
    assert.equal(hex(h.sendKeyBytes()), set.h2c_key_hex)
    assert.equal(hex(h.recvKeyBytes()), set.c2h_key_hex)
    assert.equal(hex(c.sendKeyBytes()), set.c2h_key_hex)
    assert.equal(hex(c.recvKeyBytes()), set.h2c_key_hex)
  }
})

test('v2 frames are byte-identical (counter past 2^53 included) and the peer opens them', () => {
  for (const f of v2.frames) {
    const sealer = v2Session(v2.sets[0], f.sender).withSendCounter(BigInt(f.counter))
    assert.equal(sealer.sealWithNonce(unhex(f.plaintext_hex), unhex(f.nonce_hex)), f.cipher_b64, `${f.sender} #${f.counter}`)
    const opener = v2Session(v2.sets[0], f.sender === 'host' ? 'controller' : 'host')
    assert.equal(hex(opener.open(f.cipher_b64)), f.plaintext_hex)
  }
})

test('v2 open negatives give libsodium-era errors', () => {
  for (const c of v2.negatives) assertOpen(() => v2Session(v2.sets[0], c.opener).open(c.cipher_b64), c)
})

test('Ed25519: seed → pk and deterministic signatures match libsodium', () => {
  for (const k of ed.keys) assert.equal(hex(ed25519.getPublicKey(unhex(k.seed))), k.pk)
  for (const s of ed.signatures) {
    assert.equal(hex(ed25519.sign(unhex(s.msg_hex), unhex(ed.keys[s.key].seed))), s.sig_hex)
  }
})

test('Ed25519 verifyDetached gives libsodium’s result for every case and never throws', () => {
  for (const c of ed.verify_cases) {
    let got
    assert.doesNotThrow(() => {
      got = verifyDetached(unhex(c.sig_hex), unhex(c.msg_hex), unhex(c.pk))
    }, c.id)
    assert.equal(got, c.expect, c.id)
  }
})

test('the local base64 codec is standard padded base64 for every tail length', () => {
  for (let n = 0; n <= 6; n += 1) {
    const bytes = Uint8Array.from({ length: n }, (_, i) => 0xfb - i * 37)
    const s = toBase64(bytes)
    assert.equal(s, Buffer.from(bytes).toString('base64'), `length ${n}`)
    assert.deepEqual(fromBase64(s), bytes)
  }
})
