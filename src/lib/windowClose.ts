// Closing a window, as opposed to quitting the app. Every app-initiated close of
// a window goes through the `close_window` command: Rust tells it apart from the
// native × / Alt+F4, which on Windows and Linux start the app quit. A raw
// `WebviewWindow.close()` would look like that × and quit the app (the capability
// to call it is not granted, so a forgotten one fails loudly).
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { invoke } from '@/lib/tauri'
import { singleFlight } from '@/lib/singleFlight'
import { desktopOs } from '@/lib/terminalApps'
import { isCloseWindowKey } from '@/lib/windowCloseKeys'
import { logIgnored } from '@/lib/globalErrors'

export const CLOSE_WINDOW_COMMAND = 'close_window'
export const SET_CLOSE_GUARD_COMMAND = 'set_close_guard'
export const RESOLVE_LEAVE_CHECK_COMMAND = 'resolve_leave_check'
/** Rust → one window: "may you go?" before a close, or before the app quits. */
export const WINDOW_LEAVE_CHECK_EVENT = 'window:leave-check'

export type LeavePurpose = 'close' | 'quit'
interface LeaveCheck {
  purpose: LeavePurpose
}

/** Close the window this code runs in; a guarded window asks first, the main window is hidden. */
export async function closeThisWindow(): Promise<void> {
  await invoke(CLOSE_WINDOW_COMMAND)
}

/** Close another window by label, the same way. */
export async function closeAppWindow(label: string): Promise<void> {
  await invoke(CLOSE_WINDOW_COMMAND, { label })
}

/** Ctrl+W closes the window it is pressed in (Windows / Linux). Installed once per webview. */
export function installCloseWindowKey(): void {
  const os = desktopOs(navigator.userAgent)
  if (os === 'macos') return
  // Bubble phase: the shortcut recorder (capture) and the dialogs get the key first.
  window.addEventListener('keydown', (e) => {
    if (!isCloseWindowKey(e, os)) return
    e.preventDefault()
    void closeThisWindow().catch((err) => console.warn('[window] close failed', err))
  })
}

/**
 * Make this window answer `window:leave-check`: `guard` resolves to true when it
 * may go (nothing unsaved, or the user agreed to discard), and calls `raise`
 * right before it opens a prompt (Rust does not bring the window forward). A
 * close then destroys the window; a quit reports the answer to Rust, which
 * cancels the whole quit on a refusal. `purpose` says which one asks (the
 * side chat window hands its panel back on a close only). Returns the undo,
 * for unmount. Outside the Tauri shell it throws; callers catch.
 */
export async function installCloseGuard(
  guard: (raise: () => Promise<void>, purpose: LeavePurpose) => Promise<boolean>,
): Promise<() => void> {
  const win = getCurrentWebviewWindow()
  const raise = async () => {
    try {
      await win.unminimize()
      await win.show()
      await win.setFocus()
    } catch (e) {
      console.warn('[window] raise failed', e)
    }
  }
  // One question per window: a check that arrives while a prompt is open (a
  // second ⌘W, ⌘Q after ⌘W, a quit re-asked after its timeout) shares that
  // prompt's answer. A second prompt would replace the first, which then
  // settles as "no" and cancels what the user is still answering.
  // The purpose of the check that started the flight: a later one shares its answer.
  let asked: LeavePurpose = 'close'
  const answer = singleFlight(async () => {
    try {
      return await guard(raise, asked)
    } catch (e) {
      console.warn('[window] leave check failed', e)
      return false
    }
  })
  const ask = async (purpose: LeavePurpose) => {
    asked = purpose
    const ok = await answer()
    if (purpose === 'quit') await invoke(RESOLVE_LEAVE_CHECK_COMMAND, { ok })
    else if (ok) await win.destroy()
  }
  // Listener first, registration second: Rust only asks windows that registered.
  const off = await win.listen<LeaveCheck>(WINDOW_LEAVE_CHECK_EVENT, (e) => {
    void ask(e.payload?.purpose === 'quit' ? 'quit' : 'close').catch((err) => console.warn('[window] leave check', err))
  })
  await invoke(SET_CLOSE_GUARD_COMMAND, { on: true })
  return () => {
    off()
    void invoke(SET_CLOSE_GUARD_COMMAND, { on: false }).catch((err) => logIgnored('windowClose.guardOff', err))
  }
}
