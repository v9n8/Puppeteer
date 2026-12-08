/**
 * Which E2E framing a Controller speaks with the Host of this room.
 *
 * A Host that speaks framing v2 puts a fresh 32-byte `room_nonce` in its session
 * `hs_offer`; the nonce goes into the v2 keys, so a recorded room cannot be
 * replayed into a later one. An offer without it comes from an older Host, and
 * the Controller falls back to v1 (unprotected, but it keeps working). A new
 * Host refuses v1, so a relay that strips the nonce gets no session at all.
 *
 * Relative `.ts` imports so `node --test` can load this module.
 */
import { Session, type Keypair } from '../remote/e2e/index.ts'
import { ROOM_NONCE_LEN, SessionV2, type WireSession } from '../remote/e2e/v2.ts'
import { HandshakeError } from './handshake.ts'
import { fromHex } from './protocol.ts'

export type { WireSession }

/** The offer's `room_nonce` as bytes, or null when absent or malformed (= v1). */
export function offerRoomNonce(offerJson: unknown): Uint8Array | null {
  if (typeof offerJson !== 'object' || offerJson === null) return null
  const hex = (offerJson as Record<string, unknown>).room_nonce
  if (typeof hex !== 'string' || hex.length !== ROOM_NONCE_LEN * 2) return null
  try {
    return fromHex(hex)
  } catch {
    return null
  }
}

/**
 * The session for this room: v2 when the offer carried a nonce, else v1.
 * @throws {HandshakeError} if key derivation fails.
 */
export function deriveWireSession(
  hostPub: Uint8Array,
  psk: Uint8Array,
  keypair: Keypair,
  roomNonce: Uint8Array | null,
): WireSession {
  try {
    return roomNonce
      ? SessionV2.derive('controller', psk, keypair, hostPub, roomNonce)
      : Session.derive(psk, keypair, hostPub)
  } catch (e) {
    throw new HandshakeError(`Failed to derive session key: ${(e as Error).message}`)
  }
}
