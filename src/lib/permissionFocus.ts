// Frontend half of the macOS focus hand-back for the permission window: when the
// user answers in it after coming from another app, the backend gives focus back to
// that app before the window closes, so no Puppeteer window jumps to the front.
// Kept free of Vue/Tauri imports so node --test can load it; the caller injects
// the invoke (the real local one in remote mode: the commands act on this machine).

export type FocusInvoke = <T>(cmd: string, args: Record<string, unknown>) => Promise<T>

// The permission window's footer tags its answers, because a popped-out session's
// in-conversation block sends the very same decide / answer events.
export function tagFromWindow<T extends object>(payload: T): T & { fromWindow: true } {
  return { ...payload, fromWindow: true }
}

// The answer counts only for the request the window is showing; a late answer to
// an earlier request must not mark the current one as answered in the window.
export function answeredInWindow(
  shownHead: string | null,
  payload: { request_id: string; fromWindow?: unknown },
): boolean {
  return payload.fromWindow === true && payload.request_id === shownHead
}

// Note where focus is right before the window appears. Never throws: a failure only
// means no hand-back later.
export async function captureFocus(call: FocusInvoke, label: string): Promise<void> {
  try {
    await call<void>('permission_focus_capture', { label })
  } catch (e) {
    console.error(`[permissionFocus] capture failed for ${label}`, e)
  }
}

// Hand focus back (when the backend decides it applies) right before the close.
// Never throws, so the window always closes; true = focus was handed back.
export async function releaseFocus(call: FocusInvoke, label: string, answered: boolean): Promise<boolean> {
  try {
    return (await call<boolean>('permission_focus_release', { label, answered })) === true
  } catch (e) {
    console.error(`[permissionFocus] release failed for ${label}`, e)
    return false
  }
}
