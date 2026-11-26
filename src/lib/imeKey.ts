/**
 * True while an input method (Japanese, Vietnamese…) is composing: the Enter
 * that confirms the underlined text must not also send or pick a menu item.
 * Both checks are needed: the webview can fire `compositionend` before the
 * keydown, so the confirming Enter arrives with `isComposing` false but
 * `keyCode` 229.
 */
export function isImeKey(e: Pick<KeyboardEvent, 'isComposing' | 'keyCode'>): boolean {
  return e.isComposing || e.keyCode === 229
}

/**
 * For an `@keydown.enter` handler on a text field: an Enter that confirms IME
 * text is left to the input method (no preventDefault, no action); any other
 * Enter is taken over and runs `action`. Use instead of `.enter.prevent`,
 * whose preventDefault would also fire on the confirming Enter.
 * A held Enter repeats keydown; only the first one acts, so handlers without
 * an in-flight guard (fetch, add account, reset) do not run several times.
 */
export function enterUnlessIme(e: KeyboardEvent, action: () => void): void {
  if (isImeKey(e)) return
  e.preventDefault()
  if (e.repeat) return
  action()
}

/**
 * For an `@keydown.esc` handler on a text field: the Esc that cancels IME
 * text is left to the input method (no preventDefault, no action); any other
 * Esc is taken over and runs `action`. Use instead of `.esc.prevent`, whose
 * preventDefault would also fire on the cancelling Esc. A `.stop` modifier
 * can stay: it only hides the key from ancestors, not from the input method.
 */
export function escUnlessIme(e: KeyboardEvent, action: () => void): void {
  if (isImeKey(e)) return
  e.preventDefault()
  action()
}
