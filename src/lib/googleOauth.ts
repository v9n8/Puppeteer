// Settings → Google: signing in from another machine (AU-48). The user pastes
// the address the other browser's redirect landed on; the backend answers a
// refused paste or an ended sign-in with fixed sentinels, mapped here to
// messages; a sign-in refused for a wrong Client Secret (invalid client) also
// gets its hint here. Pure, so it is unit-tested (__tests__/googleOauth.test.mjs).

/** The sign-in was cancelled by the user: no error to show. */
export const GOOGLE_OAUTH_CANCELLED = 'GOOGLE_OAUTH_CANCELLED'

const ERROR_KEYS: Record<string, string> = {
  GOOGLE_PASTE_EMPTY: 'accountLogin.googlePasteNotUrl',
  GOOGLE_PASTE_NOT_URL: 'accountLogin.googlePasteNotUrl',
  GOOGLE_PASTE_WRONG_ADDRESS: 'accountLogin.googlePasteWrongAddress',
  GOOGLE_PASTE_STATE_MISMATCH: 'accountLogin.googlePasteStateMismatch',
  GOOGLE_PASTE_NO_CODE: 'accountLogin.googlePasteNoCode',
  GOOGLE_OAUTH_NO_ATTEMPT: 'accountLogin.googleNoAttempt',
}

export function isGoogleOauthCancelled(err: unknown): boolean {
  return String(err).includes(GOOGLE_OAUTH_CANCELLED)
}

/** i18n key for a sentinel error, or null for any other error (shown as is). */
export function googleOauthErrorKey(err: unknown): string | null {
  const text = String(err).trim()
  return ERROR_KEYS[text] ?? null
}

/**
 * Whether a settled sign-in may reset the shared state: only when it is still
 * the current one, so an older attempt ending never wipes a newer one.
 */
export function isCurrentAttempt(current: string | null, attempt: string): boolean {
  return current !== null && current === attempt
}

/**
 * Whether a row's Login / Validate is off: its own check or sign-in runs, or a
 * re-auth waits on any row (one shared panel, so a second one would hide it).
 */
export function googleRowLocked(busyAccount: string | null, rowId: string, reauthWaiting: boolean): boolean {
  return busyAccount === rowId || reauthWaiting
}

export function canSubmitPaste(text: string): boolean {
  return text.trim().length > 0
}

/** Backend prefix sentinel: Google refused the Client ID / Secret pair; Google's reason follows `: `. */
export const GOOGLE_OAUTH_INVALID_CLIENT = 'GOOGLE_OAUTH_INVALID_CLIENT'

/**
 * The text to show for a failed sign-in: the invalid-client sentinel becomes its
 * hint with Google's reason; any other error is shown as is.
 */
export function googleSignInErrorText(err: unknown, t: (key: string, params: Record<string, string>) => string): string {
  const text = String(err)
  const prefix = `${GOOGLE_OAUTH_INVALID_CLIENT}: `
  // indexOf, like isGoogleOauthCancelled: tolerates an "Error: " wrapper.
  const at = text.indexOf(prefix)
  if (at < 0) return text
  // The hint adds its own ". " after the reason, so Google's trailing period would show "..".
  const reason = text.slice(at + prefix.length).trim().replace(/\.+$/, '')
  return t('cloudAccounts.google.invalidClient', { reason })
}
