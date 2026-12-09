// Keyboard guard for the permission panel: Enter means "Allow" unless the focus is on
// something that Enter already activates (button, <summary>, link) or edits.
type Focusable = { closest?: (selector: string) => unknown; isContentEditable?: boolean } | null | undefined

const ACTIVATABLE = 'button, summary, a, input, textarea, select, [contenteditable]'

export function isActivationTarget(target: unknown): boolean {
  const el = target as Focusable
  if (!el || typeof el.closest !== 'function') return false
  return el.isContentEditable === true || el.closest(ACTIVATABLE) !== null
}

// Keys pressed this soon after the prompt appears or regains focus were typed for
// another app (the window steals focus), so they must not decide the request.
export const KEY_GUARD_MS = 500
export type KeyGuardState = 'blocked' | 'open'

export function keyGuard(now: number, armedAt: number, ms = KEY_GUARD_MS): KeyGuardState {
  return now - armedAt < ms ? 'blocked' : 'open'
}
