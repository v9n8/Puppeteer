// The file viewer's "changed on disk" state: whether the text it shows still
// matches the file, and the rule that a reload never drops unsaved edits
// without asking. Kept free of Vue / Tauri / `@/` imports so it can be
// unit-tested with `node --test`.

/** Emitted by the backend watcher with `{ path }`, the canonical path the watch started on. */
export const FILE_VIEWER_CHANGED_EVENT = 'file_viewer:changed'

/** What the viewer shows, or what a re-read returned. A truncated file's `content` is empty. */
export interface ShownText {
  content: string
  truncated: boolean
}

/** `event`: the watcher saw a change; `focus`: the window came back (a change may have been missed). */
export type CheckTrigger = 'event' | 'focus'

/**
 * Next value of the "changed on disk" flag after re-reading the file; `read`
 * null = the read failed (deleted / unreadable), which counts as a change.
 * A truncated file has no text to compare: the watcher's event is trusted,
 * while a focus check only notices the size crossing the cap.
 */
export function nextChangedFlag(prev: boolean, shown: ShownText, read: ShownText | null, trigger: CheckTrigger): boolean {
  if (!read) return true
  if (read.truncated || shown.truncated) {
    return trigger === 'event' ? true : prev || read.truncated !== shown.truncated
  }
  return read.content !== shown.content
}

/**
 * Runs `reload` at once when nothing is unsaved, else only after `ask()`
 * resolves true. Returns whether it reloaded.
 */
export async function reloadAfterConfirm(dirty: boolean, ask: () => Promise<boolean>, reload: () => unknown): Promise<boolean> {
  if (dirty && !(await ask())) return false
  await reload()
  return true
}
