/**
 * Checks a password-login `hs_offer` before anything password-derived is sent.
 *
 * Order matters: the identity / pin checks run before the salt check, so a
 * pinned controller always reports the security-relevant error.
 *   1. shape (`parseHsOffer`) — malformed offers are ignored;
 *   2. the offer's `login_identity`, if present: its key must hash to its
 *      fingerprint and its signature must cover (login code, host_pub, salt);
 *   3. with a pin: no identity (a downgrade), another fingerprint, or a key that
 *      does not hash to the pin → `host_mismatch`;
 *   4. no `login_salt` → `host_outdated` (the shared legacy salt is never used
 *      from here, so a relay cannot strip the salt to get a cheaper guess).
 */
import { hostFingerprint, loginOfferMessage, verifyDetached } from '../remote/e2e/index.ts'
import { loginSaltOf } from '../lib/remoteLogin.ts'
import { fromHex, parseHsOffer } from './protocol.ts'
import type { IdentityPin } from './loginPinStore.ts'

export type LoginOfferError = 'host_mismatch' | 'host_outdated'

export interface CheckedOffer {
  hostPub: Uint8Array
  salt: Uint8Array
  /** The offer's verified identity, or `null` for a Host from before identities. */
  identity: IdentityPin | null
}

const HEX64_RE = /^[0-9a-fA-F]{64}$/
const HEX128_RE = /^[0-9a-fA-F]{128}$/

/** See the module doc. `null` = not a usable offer (ignore it, as before). */
export function checkLoginOffer(
  json: unknown,
  loginCode: string,
  pin: IdentityPin | null,
): CheckedOffer | { error: LoginOfferError } | null {
  const offer = parseHsOffer(json)
  if (!offer) return null
  const hostPub = fromHex(offer.host_pub)
  const salt = loginSaltOf(json)

  const raw = (json as Record<string, unknown>).login_identity
  let identity: IdentityPin | null = null
  if (raw !== undefined) {
    identity = verifiedIdentity(raw, loginCode, hostPub, salt ?? undefined)
    if (!identity) return { error: 'host_mismatch' }
  }
  if (pin) {
    if (!identity) return { error: 'host_mismatch' }
    if (!eqHex(identity.fingerprint, pin.fingerprint) || !eqHex(identity.public, pin.public)) {
      return { error: 'host_mismatch' }
    }
  }
  if (salt === undefined) return { error: 'host_outdated' }
  if (salt === null) return null
  return { hostPub, salt, identity }
}

/** The offer identity when its key hashes to its fingerprint and it signed this offer. */
function verifiedIdentity(raw: unknown, loginCode: string, hostPub: Uint8Array, salt: Uint8Array | undefined): IdentityPin | null {
  if (!raw || typeof raw !== 'object') return null
  const o = raw as Record<string, unknown>
  const { public: pub, fingerprint, sig } = o
  if (typeof pub !== 'string' || !HEX64_RE.test(pub)) return null
  if (typeof fingerprint !== 'string' || !HEX64_RE.test(fingerprint)) return null
  if (typeof sig !== 'string' || !HEX128_RE.test(sig)) return null
  const key = fromHex(pub.toLowerCase())
  if (!eqHex(hostFingerprint(key), fingerprint)) return null
  if (!verifyDetached(fromHex(sig.toLowerCase()), loginOfferMessage(loginCode, hostPub, salt), key)) return null
  return { login_code: loginCode, public: pub.toLowerCase(), fingerprint: fingerprint.toLowerCase() }
}

/** Case-insensitive compare without an early exit (as in `handshake.ts`). */
function eqHex(a: string, b: string): boolean {
  const x = a.toLowerCase()
  const y = b.toLowerCase()
  if (x.length !== y.length) return false
  let diff = 0
  for (let i = 0; i < x.length; i += 1) diff |= x.charCodeAt(i) ^ y.charCodeAt(i)
  return diff === 0
}
