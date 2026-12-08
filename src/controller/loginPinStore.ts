/**
 * Pinned Host login identities (Controller side).
 *
 * A Host signs every password-login offer with its long-term login identity.
 * Once this browser (or app) has seen that identity over an authenticated E2E
 * channel — a `login_granted` after a correct password, or a `session_token`
 * after link + OTP / token — it keeps it here, per (relay host, login code),
 * and `loginOffer.ts` refuses any later offer that is not signed by it before
 * anything password-derived is sent.
 *
 * Kept apart from the session token (`sessionTokenStore.ts`) on purpose: a pin
 * must outlive sign-out and the token's idle expiry. Every source is
 * authenticated, so a new pin always replaces the old one (a fresh link + OTP
 * pairing is how a reinstalled Host is trusted again). Trust on first use: the
 * very first password login in a fresh browser has no pin to check.
 */

const STORAGE_KEY = 'puppeteer.controller.loginPins.v1'
/** Pins kept; the oldest is dropped beyond this. */
export const MAX_PINS = 32

const LOGIN_CODE_RE = /^puppeteer-login-v1(\/[a-z0-9-]{1,32})?$/
const HEX64_RE = /^[0-9a-f]{64}$/

/** A Host login identity, as sent sealed by the Host. */
export interface IdentityPin {
  /** The login code the pin applies to. */
  login_code: string
  /** Ed25519 public key, lowercase hex. */
  public: string
  /** `hostFingerprint(public)`, lowercase hex. */
  fingerprint: string
}

type PinStorage = Pick<Storage, 'getItem' | 'setItem'>

interface StoredPin {
  public: string
  fingerprint: string
  /** When it was saved (ms), to drop the oldest. */
  at: number
}

/** A well-formed pin from a decoded payload field, or `null`. */
export function parsePin(raw: unknown): IdentityPin | null {
  if (!raw || typeof raw !== 'object') return null
  const o = raw as Record<string, unknown>
  if (typeof o.login_code !== 'string' || !LOGIN_CODE_RE.test(o.login_code)) return null
  if (typeof o.public !== 'string' || typeof o.fingerprint !== 'string') return null
  const pub = o.public.toLowerCase()
  const fingerprint = o.fingerprint.toLowerCase()
  if (!HEX64_RE.test(pub) || !HEX64_RE.test(fingerprint)) return null
  return { login_code: o.login_code, public: pub, fingerprint }
}

/** `relay host|login code`: the link's relay URL and the page's own relay URL
 * differ in scheme and path but name the same relay. `null` when unparsable. */
function pinKey(relayUrl: string, loginCode: string): string | null {
  try {
    return `${new URL(relayUrl).host.toLowerCase()}|${loginCode}`
  } catch {
    return null
  }
}

function readAll(storage: PinStorage): Record<string, StoredPin> {
  try {
    const parsed: unknown = JSON.parse(storage.getItem(STORAGE_KEY) ?? '{}')
    return parsed && typeof parsed === 'object' ? (parsed as Record<string, StoredPin>) : {}
  } catch {
    return {}
  }
}

/** The pin for (relay, login code), or `null` (never seen: trust on first use). */
export function loadPin(relayUrl: string, loginCode: string, storage: PinStorage = localStorage): IdentityPin | null {
  const key = pinKey(relayUrl, loginCode)
  if (!key) return null
  const stored = readAll(storage)[key]
  return parsePin(stored ? { login_code: loginCode, public: stored.public, fingerprint: stored.fingerprint } : null)
}

/** Keep `pin` for (relay, its login code), replacing any older one. */
export function savePin(relayUrl: string, pin: IdentityPin, storage: PinStorage = localStorage): void {
  const key = pinKey(relayUrl, pin.login_code)
  if (!key) return
  const all = readAll(storage)
  all[key] = { public: pin.public, fingerprint: pin.fingerprint, at: Date.now() }
  const keys = Object.keys(all).sort((a, b) => (all[a].at ?? 0) - (all[b].at ?? 0))
  for (const old of keys.slice(0, Math.max(0, keys.length - MAX_PINS))) delete all[old]
  try {
    storage.setItem(STORAGE_KEY, JSON.stringify(all))
  } catch {
    // Storage disabled/full — this browser simply stays unpinned.
  }
}

/**
 * The pin a `login_granted` payload may set: only for the code this login
 * joined and, when the offer was signed, for the identity that signed it — so
 * a Host that knows the password cannot plant a pin for another device's code.
 */
export function grantPin(payload: unknown, loginCode: string, offerIdentity: IdentityPin | null): IdentityPin | null {
  if (!payload || typeof payload !== 'object') return null
  const pin = parsePin((payload as Record<string, unknown>).login_identity)
  if (!pin || pin.login_code !== loginCode) return null
  if (offerIdentity && pin.public !== offerIdentity.public) return null
  return pin
}

/** Keep the pin a decoded `session_token` payload carries, if any. The Host's
 * login code is not known on that path, so the pin is taken as sent (the
 * channel is authenticated by link + OTP or token). */
export function savePinFrom(relayUrl: string, payload: unknown, storage: PinStorage = localStorage): void {
  if (!payload || typeof payload !== 'object') return
  const pin = parsePin((payload as Record<string, unknown>).login_identity)
  if (pin) savePin(relayUrl, pin, storage)
}
