// Pure helpers for the phone pairing panel (components/remote/RemotePairingPanel.vue):
// pairing-code layout, countdown, failure reason and idle-expiry text. Kept free of
// Vue / store imports so they can be unit-tested with node --test.

/** The `RemoteStatus` fields that tell whether a phone is paired (see stores/remoteControl.ts). */
export interface PairedStatus {
  session_authenticated: boolean
  session_idle_expires_at: number | null
}

/** Phases of the pairing panel. */
export type PairingPhase =
  | 'creating'
  | 'waiting-for-scan'
  | 'controller-joined'
  | 'connected'
  | 'paired'
  | 'auth-failed'
  | 'expired'
  | 'error'
  | 'disabled'

/** Step of the ① scan → ② enter code → ③ done guide; null when the guide is hidden. */
export type PairingStep = 1 | 2 | 3 | null

/** A translation key with its params, so the caller renders it with its own `t`. */
export interface I18nText {
  key: string
  params: Record<string, number>
}

/** "482917" → "482 917": two groups of three read aloud and typed more easily. */
export function formatPairingCode(otp: string): string {
  const code = otp.trim()
  return /^\d{6}$/.test(code) ? `${code.slice(0, 3)} ${code.slice(3)}` : code
}

/** Whole seconds until `expiresAt` (unix seconds), never below 0. */
export function secondsLeft(expiresAt: number, now: number): number {
  return Math.max(0, Math.floor(expiresAt - now))
}

/** 102 → "1:42". */
export function formatCountdown(secs: number): string {
  const s = Math.max(0, Math.floor(secs))
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}

/** The `remote://auth-failed` reason as a translation key; an unknown reason gets the generic line. */
export function authFailKey(reason: string): string {
  if (reason === 'bad_otp') return 'remote.session.reason.badOtp'
  if (reason === 'locked') return 'remote.session.reason.locked'
  return 'remote.session.reason.unknown'
}

export function pairingStep(phase: PairingPhase): PairingStep {
  switch (phase) {
    case 'creating':
    case 'waiting-for-scan':
      return 1
    case 'controller-joined':
    case 'auth-failed':
      return 2
    case 'connected':
      return 3
    default:
      return null
  }
}

/**
 * Whether a phone is paired: it is signed in now, or its stored credential lets it
 * sign in again without a code. Creating a new link signs that phone out, so the
 * panel asks first. With `now` (unix seconds), a credential already past its idle
 * expiry no longer counts: that phone needs a code anyway.
 */
export function hasPairedPhone(s: PairedStatus | null | undefined, now?: number): boolean {
  if (!s) return false
  if (s.session_authenticated) return true
  if (s.session_idle_expires_at == null) return false
  return now == null || s.session_idle_expires_at > now
}

/**
 * Whether "Pair another phone" must ask first. In `connected` / `paired` the panel
 * already knows a phone is paired, even while the status refresh after sign-in is
 * pending or failed (the status from minting the link still says nobody is).
 */
export function needsRepairConfirm(phase: PairingPhase, s: PairedStatus | null | undefined, now?: number): boolean {
  return phase === 'connected' || phase === 'paired' || hasPairedPhone(s, now)
}

/** Time left before the idle session token expires, as `remote.session.idleLeft.*`. */
export function idleLeft(secs: number): I18nText {
  const s = Math.max(0, Math.floor(secs))
  const d = Math.floor(s / 86400)
  const h = Math.floor((s % 86400) / 3600)
  const m = Math.floor((s % 3600) / 60)
  if (d > 0) return { key: 'remote.session.idleLeft.days', params: { d, h } }
  if (h > 0) return { key: 'remote.session.idleLeft.hours', params: { h, m } }
  return { key: 'remote.session.idleLeft.minutes', params: { m } }
}
