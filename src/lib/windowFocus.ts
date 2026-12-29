// The part of a Tauri WebviewWindow that focusing needs. A structural type keeps
// this module free of Tauri imports, so node tests can load it.
interface FocusableWindow {
  unminimize(): Promise<unknown>
  show(): Promise<unknown>
  setFocus(): Promise<unknown>
}

/** Bring an existing window to the front. Returns false if it's mid-teardown. */
export async function focusWindow(win: FocusableWindow): Promise<boolean> {
  try {
    await win.unminimize()
    await win.show()
    await win.setFocus()
    return true
  } catch {
    return false
  }
}
