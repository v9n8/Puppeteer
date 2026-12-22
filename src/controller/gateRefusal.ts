/**
 * What a Controller shows when the Host refuses its auth gate with an
 * authentic `auth_result{ok:false}`.
 *
 * No Host version ever sent `ok:false` before the E2E v2 refusal of outdated
 * Controllers. So on v1 (the offer had no `room_nonce`) such a refusal means the
 * Host is new and the relay stripped the v2 advertisement: show the
 * "handshake altered" error, not the outdated-controller text meant for old pages.
 *
 * No imports: the desktop remote window reads the sentinel without pulling in
 * the E2E stack.
 */

/** Put in `lastError`; each surface maps it to `controller.session.handshakeAltered`. */
export const HANDSHAKE_ALTERED_ERROR = 'e2e:handshake_altered'

/** The error for a refused gate, given whether this room negotiated v2. */
export function gateRefusalError(v2: boolean, reason?: string | null): string {
  return v2 ? reason || 'Authentication failed — please try again.' : HANDSHAKE_ALTERED_ERROR
}

/** The Host has Remote Desktop off; the desktop remote window says so on its banner. */
export const HOST_DESKTOP_OFF_ERROR = 'remote_desktop_off'
