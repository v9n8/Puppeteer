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
