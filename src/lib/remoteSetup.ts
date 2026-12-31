// Rules of the Remote control setup (components/remote/RemoteSetup*.vue) and of the
// Connection / Security settings: required fields, what a relay check allows, this
// computer's name and the master password length. Pure so it can be unit-tested.
import { relayCheckLine, type RelayCheck } from './relayCheck.ts'
import { backendErrorText, errorCode } from './backendError.ts'
import { DEVICE_ALIAS_RE } from './remoteLogin.ts'

type Translate = (key: string, params?: Record<string, unknown>) => string

export type SetupStep = 1 | 2 | 3

// Must match `MIN_MASTER_PASSWORD_LEN` in `src-tauri/src/secrets.rs`.
export const MIN_MASTER_PASSWORD_LEN = 12

/** The token may stay blank only when one is already saved (the backend keeps it). */
export function relayFieldsError(url: string, token: string, hasSavedToken: boolean): 'urlRequired' | 'tokenRequired' | null {
  if (!url.trim()) return 'urlRequired'
  if (!token.trim() && !hasSavedToken) return 'tokenRequired'
  return null
}

/** `next`: save and go on. `override`: show why, offer "Continue anyway". `block`: show why, stop. */
export type RelayGo = 'next' | 'override' | 'block'

/** The field a relay message is shown under, so the user fixes the right value. */
export type RelayField = 'url' | 'token'

export interface RelayVerdict {
  go: RelayGo
  line: string
  field: RelayField
}

/** A missing token is the token field's error; anything else (bad URL, unreachable, off…) the URL's. */
export function relayErrorField(e: unknown): RelayField {
  return errorCode(e).code === 'remote_auth_token_missing' ? 'token' : 'url'
}

/**
 * What a relay check lets setup do. An accepted token goes on; a refused token or a
 * relay it cannot reach stops; any other answer (no reply, nothing checked, a value a
 * newer backend may add) shows the reason and lets the user go on anyway.
 */
export function relayDecision(r: RelayCheck, t: Translate): RelayVerdict {
  const line = relayCheckLine(r, t)
  if (!r.reachable) return { go: 'block', line, field: 'url' }
  if (r.token === 'rejected') return { go: 'block', line, field: 'token' }
  return { go: r.token === 'accepted' ? 'next' : 'override', line, field: 'url' }
}

/** The check itself failed (bad URL, Remote control off…): stop, with the coded message in words. */
export function relayErrorDecision(e: unknown, t: Translate): RelayVerdict & { go: 'block' } {
  const msg = (typeof e === 'string' ? e : e instanceof Error ? e.message : '').trim()
  return { go: 'block', line: msg ? backendErrorText(msg, t) : t('remote.setup.relay.checkFailed'), field: relayErrorField(msg) }
}

/** This computer's name as the backend stores it (`login::valid_alias`); empty = none. */
export function normalizeAlias(input: string): { ok: true; alias: string } | { ok: false } {
  const alias = input.trim().toLowerCase()
  return DEVICE_ALIAS_RE.test(alias) ? { ok: true, alias } : { ok: false }
}

/** Saves this computer's name. Renaming never needs the relay: only the name is sent. */
export async function saveComputerName(
  store: { setDeviceAlias(alias: string): Promise<void> },
  input: string,
  current: string | null,
): Promise<'saved' | 'unchanged' | 'invalid'> {
  const n = normalizeAlias(input)
  if (!n.ok) return 'invalid'
  if (n.alias === (current ?? '')) return 'unchanged'
  await store.setDeviceAlias(n.alias)
  return 'saved'
}

/** Blank means no password; otherwise it counts characters, like Rust's `chars()`. */
export function masterPasswordError(pw: string): 'tooShort' | null {
  return pw.trim() && [...pw].length < MIN_MASTER_PASSWORD_LEN ? 'tooShort' : null
}

/** The step "Back" goes to; null leaves setup. */
export function setupBack(step: SetupStep): SetupStep | null {
  return step === 1 ? null : ((step - 1) as SetupStep)
}
