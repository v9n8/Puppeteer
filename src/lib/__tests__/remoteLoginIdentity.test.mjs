// Cross-language vectors for the Host login identity: the same file is checked
// by remote-e2e (tests/login_identity_it.rs), the relay (src/identity.rs) and
// the Host (remote/login_identity.rs).
// Run: node --test src/lib/__tests__/remoteLoginIdentity.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import sodium from 'libsodium-wrappers'
import {
  deriveSession,
  generateKeypair,
  hostFingerprint,
  loginOfferMessage,
  ready,
  verifyDetached,
} from '../../remote/e2e/index.ts'

const v = JSON.parse(readFileSync(new URL('../../../remote-e2e/vectors/login_identity.json', import.meta.url), 'utf8'))
const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('')
const unhex = (s) => Uint8Array.from(s.match(/../g), (h) => parseInt(h, 16))

test('the login offer message and signature match the Rust vector', async () => {
  await ready()
  const msg = loginOfferMessage(v.login_code, unhex(v.host_eph_pub_hex), unhex(v.salt_hex))
  assert.equal(hex(msg), v.offer_message_hex)
  assert.equal(hex(loginOfferMessage(v.login_code, unhex(v.host_eph_pub_hex))), v.offer_message_no_salt_hex)
  const kp = sodium.crypto_sign_seed_keypair(unhex(v.seed_hex))
  assert.equal(hex(kp.publicKey), v.identity_public_hex)
  assert.equal(hostFingerprint(kp.publicKey), v.identity_fingerprint_hex)
  assert.equal(hex(sodium.crypto_sign_detached(msg, kp.privateKey)), v.offer_sig_hex, 'Ed25519 is deterministic')
  assert.equal(verifyDetached(unhex(v.offer_sig_hex), msg, kp.publicKey), true)
})

test('verifyDetached refuses another message, key or a malformed signature', async () => {
  await ready()
  const pub = unhex(v.identity_public_hex)
  const sig = unhex(v.offer_sig_hex)
  const attacker = generateKeypair()
  const forged = loginOfferMessage(v.login_code, attacker.publicKey, unhex(v.salt_hex))
  assert.equal(verifyDetached(sig, forged, pub), false, 'the genuine signature does not cover a swapped eph key')
  assert.equal(verifyDetached(sig, unhex(v.offer_message_hex), sodium.crypto_sign_seed_keypair(new Uint8Array(32).fill(7)).publicKey), false)
  assert.equal(verifyDetached(sig.subarray(0, 63), unhex(v.offer_message_hex), pub), false)
  assert.equal(verifyDetached(sig, unhex(v.offer_message_hex), pub.subarray(0, 31)), false)
})

test('a replayed genuine offer does not let the replayer open the proof frame', async () => {
  await ready()
  const psk = new Uint8Array(32).fill(9)
  const host = generateKeypair()
  const ctrl = generateKeypair()
  const frame = deriveSession(psk, ctrl, host.publicKey).seal(new TextEncoder().encode('{"kind":"cmd"}'))
  assert.equal(new TextDecoder().decode(deriveSession(psk, host, ctrl.publicKey).open(frame)), '{"kind":"cmd"}')
  // Same psk (password guessed right), genuine signed host_pub, but not its secret.
  const replayer = generateKeypair()
  assert.throws(() => deriveSession(psk, replayer, ctrl.publicKey).open(frame))
})
