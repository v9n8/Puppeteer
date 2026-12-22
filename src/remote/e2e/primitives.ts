/**
 * The only module that touches the crypto libraries. Every primitive keeps the
 * exact semantics of the libsodium (0.8.4 wrappers) calls it replaced, pinned by
 * `remote-e2e/vectors/libsodium_compat*.json` (generated with libsodium before
 * the switch) in both TS (`remoteE2eCompat.test.mjs`) and Rust
 * (`remote-e2e/tests/libsodium_compat.rs`, dryoc).
 *
 * Primitives come from the audited, pure-JS `@noble/*` packages (no WASM init,
 * tree-shakeable). Only the base64 / hex codecs are local, because libsodium's
 * strict `ORIGINAL` decoder has to be reproduced byte for byte.
 */
import { xchacha20poly1305 } from '@noble/ciphers/chacha.js'
import { ed25519, x25519 } from '@noble/curves/ed25519.js'
import { bytesToNumberLE, concatBytes, equalBytes } from '@noble/curves/utils.js'
import { blake2b } from '@noble/hashes/blake2.js'
import { sha512 } from '@noble/hashes/sha2.js'

/** `n` bytes from the platform CSPRNG (libsodium `randombytes_buf`). */
export function randomBytes(n: number): Uint8Array {
  return crypto.getRandomValues(new Uint8Array(n))
}

/**
 * X25519 (libsodium `crypto_scalarmult`). `null` when the peer key is low-order
 * or the shared secret is all zero — libsodium refuses both.
 */
export function scalarmult(secretKey: Uint8Array, publicKey: Uint8Array): Uint8Array | null {
  let dh: Uint8Array
  try {
    dh = x25519.getSharedSecret(secretKey, publicKey)
  } catch {
    return null
  }
  // noble already throws on a zero result; this keeps the check here, without
  // a data-dependent branch, should that ever change.
  let acc = 0
  for (const b of dh) acc |= b
  return acc === 0 ? null : dh
}

/** X25519 public key of `secretKey` (libsodium `crypto_scalarmult_base`). */
export function scalarmultBase(secretKey: Uint8Array): Uint8Array {
  return x25519.getPublicKey(secretKey)
}

/**
 * BLAKE2b (libsodium `crypto_generichash`): a null or empty key means unkeyed;
 * keys of 1..64 bytes are accepted, a longer key throws.
 */
export function generichash(outLen: number, msg: Uint8Array, key: Uint8Array | null): Uint8Array {
  return blake2b(msg, { dkLen: outLen, key: key && key.length > 0 ? key : undefined })
}

/** XChaCha20-Poly1305 IETF, combined `ct ‖ tag16` (libsodium `…_ietf_encrypt`). */
export function aeadSeal(key: Uint8Array, nonce: Uint8Array, ad: Uint8Array, plaintext: Uint8Array): Uint8Array {
  return xchacha20poly1305(key, nonce, ad).encrypt(plaintext)
}

/** Inverse of {@link aeadSeal}; `null` when authentication fails. */
export function aeadOpen(key: Uint8Array, nonce: Uint8Array, ad: Uint8Array, ciphertext: Uint8Array): Uint8Array | null {
  try {
    return xchacha20poly1305(key, nonce, ad).decrypt(ciphertext)
  } catch {
    return null
  }
}

const L = ed25519.Point.Fn.ORDER

/**
 * Detached Ed25519 verify with libsodium's rules (`crypto_sign_verify_detached`):
 * `S < L`, `R` not small-order, `A` canonical and not small-order, then the
 * cofactorless equation `encode([S]B − [k]A) == R`. noble's strict verify is the
 * gate (it checks `A` and `S`), but it uses the cofactored equation and accepts a
 * small-order or mixed-order `R`, so both are refused here as libsodium does.
 * Never throws.
 */
export function verifyEd25519Detached(sig: Uint8Array, msg: Uint8Array, publicKey: Uint8Array): boolean {
  if (sig.length !== 64 || publicKey.length !== 32) return false
  try {
    const r = sig.subarray(0, 32)
    const s = bytesToNumberLE(sig.subarray(32))
    if (s >= L) return false
    if (ed25519.Point.fromBytes(r, true).isSmallOrder()) return false
    if (!ed25519.verify(sig, msg, publicKey, { zip215: false })) return false
    const k = bytesToNumberLE(sha512(concatBytes(r, publicKey, msg))) % L
    const a = ed25519.Point.fromBytes(publicKey)
    return equalBytes(ed25519.Point.BASE.multiplyUnsafe(s).subtract(a.multiplyUnsafe(k)).toBytes(), r)
  } catch {
    return false
  }
}

/** Lowercase hex (libsodium `to_hex`). */
export function toHex(bytes: Uint8Array): string {
  let out = ''
  for (const b of bytes) out += b.toString(16).padStart(2, '0')
  return out
}

const B64_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'
const B64_LOOKUP: Int16Array = (() => {
  const t = new Int16Array(128).fill(-1)
  for (let i = 0; i < B64_ALPHABET.length; i += 1) t[B64_ALPHABET.charCodeAt(i)] = i
  return t
})()

/** Standard padded base64 (libsodium `to_base64(…, ORIGINAL)`). */
export function toBase64(bytes: Uint8Array): string {
  let out = ''
  let i = 0
  for (; i + 2 < bytes.length; i += 3) {
    const n = (bytes[i] << 16) | (bytes[i + 1] << 8) | bytes[i + 2]
    out += B64_ALPHABET[n >> 18] + B64_ALPHABET[(n >> 12) & 63] + B64_ALPHABET[(n >> 6) & 63] + B64_ALPHABET[n & 63]
  }
  const rest = bytes.length - i
  if (rest === 1) {
    const n = bytes[i] << 16
    out += `${B64_ALPHABET[n >> 18]}${B64_ALPHABET[(n >> 12) & 63]}==`
  } else if (rest === 2) {
    const n = (bytes[i] << 16) | (bytes[i + 1] << 8)
    out += `${B64_ALPHABET[n >> 18]}${B64_ALPHABET[(n >> 12) & 63]}${B64_ALPHABET[(n >> 6) & 63]}=`
  }
  return out
}

/**
 * Strict decode, as libsodium `from_base64(…, ORIGINAL)`: padding required, no
 * whitespace or URL-safe symbols, unused trailing bits must be zero.
 * @throws {Error} on any violation.
 */
export function fromBase64(s: string): Uint8Array {
  if (s.length % 4 !== 0) throw new Error('bad base64 length')
  const pad = s.endsWith('==') ? 2 : s.endsWith('=') ? 1 : 0
  const dataLen = s.length - pad
  const out = new Uint8Array((dataLen * 3) >> 2)
  let acc = 0
  let accBits = 0
  let o = 0
  for (let i = 0; i < dataLen; i += 1) {
    const c = s.charCodeAt(i)
    const v = c < 128 ? B64_LOOKUP[c] : -1
    if (v < 0) throw new Error('bad base64 character')
    acc = ((acc << 6) | v) & 0xfff
    accBits += 6
    if (accBits >= 8) {
      accBits -= 8
      out[o] = (acc >> accBits) & 0xff
      o += 1
    }
  }
  if ((acc & ((1 << accBits) - 1)) !== 0) throw new Error('non-canonical base64')
  return out
}
