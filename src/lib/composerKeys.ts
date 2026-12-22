// What an Enter-family key does in the session composer, and whether a
// Cmd/Ctrl+Enter send goes on to the next unread session. Pure, so every OS /
// IME / pop-out / setting case is tested by `node --test` (composerKeys.test.mjs).
import { isImeKey } from './imeKey.ts'

export const SEND_AND_NEXT_SETTING_KEY = 'keymap.send_and_next'

/** On by default: only a saved 'false' turns it off. */
export function sendAndNextOn(raw: string | null | undefined): boolean {
  return raw !== 'false'
}

export type ComposerEnterAction = 'none' | 'send' | 'sendAndNext'

export interface ComposerKey {
  key: string
  shiftKey: boolean
  metaKey: boolean
  ctrlKey: boolean
  isComposing: boolean
  keyCode: number
}

/**
 * The composer's Enter (open slash / mention menus are handled before this).
 * Cmd+Enter on macOS, Ctrl+Enter elsewhere, also opens the next unread session;
 * the other modifier stays a plain send, as before. A pop-out window shows one
 * session only, so there it just sends.
 */
export function composerEnterAction(
  e: ComposerKey,
  opts: { isMac: boolean; sendAndNext: boolean; isSessionWindow: boolean },
): ComposerEnterAction {
  if (isImeKey(e)) return 'none'
  if (e.key !== 'Enter' || e.shiftKey) return 'none'
  const mod = opts.isMac ? e.metaKey : e.ctrlKey
  return mod && opts.sendAndNext && !opts.isSessionWindow ? 'sendAndNext' : 'send'
}

export type SendNextStep = 'stay' | 'noUnread' | 'open'

/**
 * After a Cmd/Ctrl+Enter send: a refused or failed send keeps the user on the
 * session to see why, and so does a session switch made while it was sending.
 */
export function sendNextStep(s: { delivered: boolean; sameRun: boolean; hasNext: boolean }): SendNextStep {
  if (!s.delivered || !s.sameRun) return 'stay'
  return s.hasNext ? 'open' : 'noUnread'
}
