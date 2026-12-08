/**
 * E2E framing v2 (TS twin of `remote-e2e/src/v2.rs`, byte for byte).
 *
 * v1 uses one key for both directions and binds only the version byte, so a
 * relay can replay a frame, reflect it to its author, or carry a recorded room
 * into a new one. v2 adds:
 *   - KDF: root = BLAKE2b(key = psk, CONTEXT_V2 ‖ 0x02 ‖ host_pub ‖ controller_pub ‖ room_nonce ‖ dh),
 *     one key per direction = BLAKE2b(key = root, label);
 *   - frame: 0x02 ‖ dir(1) ‖ counter(u64 BE) ‖ nonce(24) ‖ aead_ct, the 10-byte header is the AEAD AD;
 *   - receiver: accepts only a counter above the highest accepted one (gaps allowed).
 * The counter is a `bigint`, so no precision is lost past 2^53.
 */
import sodium from 'libsodium-wrappers'
import { E2eError, KEY_LEN, NONCE_LEN, PUB_LEN, TAG_LEN, assertLen, concat, textBytes, type Keypair } from './index.ts'

/** Wire format version of a v2 frame (first byte). */
export const E2E_VERSION_V2 = 0x02
const CONTEXT_V2 = 'puppeteer-remote-e2e/v2'
const LABEL_H2C = 'puppeteer-remote-e2e/v2/host-to-controller'
const LABEL_C2H = 'puppeteer-remote-e2e/v2/controller-to-host'
/** Direction byte of a Host → Controller frame. */
export const DIR_H2C = 0x01
/** Direction byte of a Controller → Host frame. */
export const DIR_C2H = 0x02
/** `version ‖ dir ‖ u64 counter`, authenticated as AEAD associated data. */
export const HEADER_LEN = 10
/** Length of the Host's per-room nonce. */
export const ROOM_NONCE_LEN = 32
/** Reserved: never sent, so the counter never wraps. */
const COUNTER_MAX = 0xffff_ffff_ffff_ffffn

export type Role = 'host' | 'controller'

/** What the connection needs from a session, v1 or v2. */
export interface WireSession {
  seal(plaintext: Uint8Array): string
  open(cipherB64: string): Uint8Array
}

/** A v2 session: one key per direction plus the two counters (both start at 0). */
export class SessionV2 implements WireSession {
  private readonly sendKey: Uint8Array
  private readonly recvKey: Uint8Array
  private readonly sendDir: number
  private readonly recvDir: number
  private sendNext = 0n
  private recvNext = 0n

  private constructor(sendKey: Uint8Array, recvKey: Uint8Array, sendDir: number) {
    this.sendKey = sendKey
    this.recvKey = recvKey
    this.sendDir = sendDir
    this.recvDir = sendDir === DIR_H2C ? DIR_C2H : DIR_H2C
  }

  /**
   * Derives both direction keys. Call `ready()` first.
   * @throws {E2eError} on bad lengths or a degenerate ECDH result.
   */
  static derive(role: Role, psk: Uint8Array, myKeypair: Keypair, theirPublic: Uint8Array, roomNonce: Uint8Array): SessionV2 {
    if (psk.length === 0) throw new E2eError('psk must not be empty')
    assertLen(theirPublic, PUB_LEN, 'peer public key')
    assertLen(roomNonce, ROOM_NONCE_LEN, 'room nonce')
    let dh: Uint8Array
    try {
      dh = sodium.crypto_scalarmult(myKeypair.secretKey, theirPublic)
    } catch {
      throw new E2eError('x25519 shared secret is degenerate')
    }
    const [hostPub, controllerPub] = role === 'host' ? [myKeypair.publicKey, theirPublic] : [theirPublic, myKeypair.publicKey]
    const material = concat([textBytes(CONTEXT_V2), new Uint8Array([E2E_VERSION_V2]), hostPub, controllerPub, roomNonce, dh])
    const root = sodium.crypto_generichash(KEY_LEN, material, psk)
    const h2c = sodium.crypto_generichash(KEY_LEN, textBytes(LABEL_H2C), root)
    const c2h = sodium.crypto_generichash(KEY_LEN, textBytes(LABEL_C2H), root)
    return role === 'host' ? new SessionV2(h2c, c2h, DIR_H2C) : new SessionV2(c2h, h2c, DIR_C2H)
  }

  /** Starts the send counter at `next` (tests and vectors: gaps, exhaustion). */
  withSendCounter(next: bigint): this {
    this.sendNext = next
    return this
  }

  /** The send key (exposed for test-vector checks only). */
  sendKeyBytes(): Uint8Array {
    return this.sendKey
  }

  /** The receive key (exposed for test-vector checks only). */
  recvKeyBytes(): Uint8Array {
    return this.recvKey
  }

  /**
   * Seals with a fresh random nonce and the next send counter.
   * @throws {E2eError} once every counter has been used.
   */
  seal(plaintext: Uint8Array): string {
    return this.sealWithNonce(plaintext, sodium.randombytes_buf(NONCE_LEN))
  }

  /**
   * Seals with a caller-supplied nonce (deterministic, for vectors). Still takes the next counter.
   * @throws {E2eError} on a bad nonce length or an exhausted counter.
   */
  sealWithNonce(plaintext: Uint8Array, nonce: Uint8Array): string {
    assertLen(nonce, NONCE_LEN, 'nonce')
    if (this.sendNext >= COUNTER_MAX) throw new E2eError('send counter exhausted')
    const header = new Uint8Array(HEADER_LEN)
    header[0] = E2E_VERSION_V2
    header[1] = this.sendDir
    new DataView(header.buffer).setBigUint64(2, this.sendNext, false)
    this.sendNext += 1n
    const aeadCt = sodium.crypto_aead_xchacha20poly1305_ietf_encrypt(plaintext, header, null, nonce, this.sendKey)
    return sodium.to_base64(concat([header, nonce, aeadCt]), sodium.base64_variants.ORIGINAL)
  }

  /**
   * Opens a v2 `cipher`. Only an authenticated frame whose counter is above the
   * highest accepted one moves the receive window; a rejected frame changes nothing.
   * @throws {E2eError} on a malformed, foreign-version, reflected, replayed or forged frame.
   */
  open(cipherB64: string): Uint8Array {
    let frame: Uint8Array
    try {
      frame = sodium.from_base64(cipherB64, sodium.base64_variants.ORIGINAL)
    } catch {
      throw new E2eError('cipher is not valid base64')
    }
    if (frame.length < HEADER_LEN + NONCE_LEN + TAG_LEN) throw new E2eError('malformed cipher frame')
    if (frame[0] !== E2E_VERSION_V2) throw new E2eError(`unsupported e2e version: ${frame[0]}`)
    if (frame[1] === this.sendDir) throw new E2eError('frame sealed by this side')
    if (frame[1] !== this.recvDir) throw new E2eError('malformed cipher frame')
    const counter = new DataView(frame.buffer, frame.byteOffset, frame.byteLength).getBigUint64(2, false)
    if (counter === COUNTER_MAX) throw new E2eError('malformed cipher frame')
    if (counter < this.recvNext) throw new E2eError('replayed or reordered frame')
    let plaintext: Uint8Array
    try {
      plaintext = sodium.crypto_aead_xchacha20poly1305_ietf_decrypt(
        null,
        frame.subarray(HEADER_LEN + NONCE_LEN),
        frame.subarray(0, HEADER_LEN),
        frame.subarray(HEADER_LEN, HEADER_LEN + NONCE_LEN),
        this.recvKey,
      )
    } catch {
      throw new E2eError('aead authentication failed')
    }
    this.recvNext = counter + 1n
    return plaintext
  }
}
