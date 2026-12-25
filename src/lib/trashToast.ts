// The "Moved to the Trash · Undo" toast every kind shows after a delete, built on the
// shared undo toast. An undo is a restore, which a name now taken by a live item
// can refuse: that error shows translated.

import { backendErrorText } from './backendError.ts'
import { createUndoable, type UndoToastDeps } from './undoToast.ts'

export interface TrashToastDeps {
  toast: UndoToastDeps['toast']
  t: (key: string, params?: Record<string, unknown>) => string
}

/** `movedToTrash(name, undo)` / `movedToTrashMany(count, undo)`: the toast after a delete. */
export function createTrashToast({ toast, t }: TrashToastDeps) {
  const undoable = createUndoable({ toast, t })
  const translated = (undo: () => Promise<unknown>) => () =>
    undo().catch((e: unknown) => {
      throw backendErrorText(e, t)
    })
  return {
    movedToTrash: (name: string, undo: () => Promise<unknown>) =>
      undoable(t('trash.toast.moved', { name }), translated(undo)),
    movedToTrashMany: (count: number, undo: () => Promise<unknown>) =>
      undoable(t('trash.toast.movedMany', { count }), translated(undo)),
  }
}
