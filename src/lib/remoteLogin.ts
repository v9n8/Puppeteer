/**
 * Password-login constants + password stretching for the Remote Control
 * controller (pure, WebCrypto only). Mirrors `src-tauri/src/remote/login.rs`:
 * the E2E PSK is `deriveEffectivePsk(LOGIN_LINK_SECRET, await stretchPassword(pw, salt))`,
 * `salt` being the one in the Host's `hs_offer`.
 */

/** Rendezvous code of the Host's password-login slot (public by design). */
export const LOGIN_CODE = 'puppeteer-login-v1'
/** Device aliases: `[a-z0-9-]{0,32}`, empty = none (see `login::valid_alias`). */
export const DEVICE_ALIAS_RE = /^[a-z0-9-]{0,32}$/

/**
 * The login code of the Host named `alias` — `puppeteer-login-v1` or
 * `puppeteer-login-v1/<alias>`. Mirrors `login::login_code` in Rust.
 */
export function loginCodeFor(alias?: string): string {
  const a = alias?.trim()
  return a ? `${LOGIN_CODE}/${a}` : LOGIN_CODE
}

/** Public stand-in for the link secret in the login KDF. */
export const LOGIN_LINK_SECRET =
  '7075707065746565722072656d6f7465206c6f67696e207631207075626b6579'
/** The salt every Host shared before per-Host salts; a Host whose offer has no salt still uses it. */
const LEGACY_SALT = 'puppeteer-remote-login-v1'
export const PBKDF2_ROUNDS = 210_000

/**
 * PBKDF2-HMAC-SHA256(password, salt) → lowercase hex (the login KDF's `secret2`).
 * No `salt`: the legacy shared one.
 */
export async function stretchPassword(password: string, salt?: Uint8Array): Promise<string> {
  const enc = new TextEncoder()
  const key = await crypto.subtle.importKey('raw', enc.encode(password), 'PBKDF2', false, ['deriveBits'])
  const bits = await crypto.subtle.deriveBits(
    { name: 'PBKDF2', hash: 'SHA-256', salt: salt ?? enc.encode(LEGACY_SALT), iterations: PBKDF2_ROUNDS },
    key,
    256,
  )
  return Array.from(new Uint8Array(bits), (b) => b.toString(16).padStart(2, '0')).join('')
}

/**
 * The Host's PBKDF2 salt in a login `hs_offer` JSON (16 bytes, hex). `undefined`
 * when the offer has none (a Host that predates per-Host salts: the legacy salt
 * applies), `null` when it is malformed.
 */
export function loginSaltOf(offer: unknown): Uint8Array | undefined | null {
  if (!offer || typeof offer !== 'object') return null
  const salt = (offer as Record<string, unknown>).login_salt
  if (salt === undefined) return undefined
  if (typeof salt !== 'string' || !/^[0-9a-fA-F]{32}$/.test(salt)) return null
  return Uint8Array.from({ length: 16 }, (_, i) => parseInt(salt.slice(i * 2, i * 2 + 2), 16))
}

/** The relay WebSocket URL served next to this controller page. */
export function sameOriginRelayUrl(loc: { protocol: string; host: string }): string {
  return `${loc.protocol === 'https:' ? 'wss' : 'ws'}://${loc.host}/ws`
}

/**
 * The relay WebSocket URL for a configured relay address: a `ws(s)://` URL is
 * used as is, an `http(s)://` one becomes `ws(s)://host/ws`. `null` when unset
 * or unparsable.
 */
export function relayWsUrl(configured: string): string | null {
  const raw = configured.trim()
  if (!raw) return null
  let url: URL
  try {
    url = new URL(raw)
  } catch {
    return null
  }
  if (url.protocol === 'ws:' || url.protocol === 'wss:') return raw
  if (url.protocol === 'https:') return `wss://${url.host}/ws`
  if (url.protocol === 'http:') return `ws://${url.host}/ws`
  return null
}
