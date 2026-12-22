// One "done · Undo" toast for every reversible action on a session (archive, pin,
// protect, flag, read / unread, Trash). The toast, its 6 s lifetime and the failure
// handling live here so the actions only say what to undo.

/** How long a "… · Undo" toast stays, so Undo can be reached. */
export const UNDO_TOAST_MS = 6000

export interface UndoToastDeps {
  toast: {
    success: (message: string, duration: number, action: { label: string; run: () => void }) => unknown
    error: (message: string) => unknown
  }
  t: (key: string) => string
}

/** `undoable(message, undo)`: a success toast whose Undo button runs `undo`; a rejection shows an error toast. */
export function createUndoable({ toast, t }: UndoToastDeps) {
  return function undoable(message: string, undo: () => Promise<unknown>): void {
    toast.success(message, UNDO_TOAST_MS, {
      label: t('run.archive.undo'),
      run: () => {
        undo().catch((e) => toast.error(String(e)))
      },
    })
  }
}
