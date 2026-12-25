// Toggle the bookmark on one side of one turn. Removing one shows an Undo toast
// that adds the same bookmark back; adding one needs no toast (the mark shows).
// Kept free of Vue / Tauri / `@/` imports so `node --test` can load it.

import type { BookmarkSide, RunBookmark } from './bookmarks.ts'

export interface BookmarkToggleDeps {
  add: (runId: string, logOffset: number, side: BookmarkSide, label: string) => Promise<unknown>
  remove: (id: string) => Promise<void>
  undoable: (message: string, undo: () => Promise<unknown>) => void
  t: (key: string) => string
  reload: () => Promise<void>
}

/** The turn a new bookmark goes on. */
export interface BookmarkTarget {
  runId: string
  offset: number
  side: BookmarkSide
  label: string
}

/** Removes `existing` (with Undo) or adds one at `target`. A failed call rejects and shows no toast. */
export async function toggleBookmarkAt(deps: BookmarkToggleDeps, existing: RunBookmark | undefined, target: BookmarkTarget): Promise<void> {
  if (!existing) {
    await deps.add(target.runId, target.offset, target.side, target.label)
    return
  }
  await deps.remove(existing.id)
  deps.undoable(deps.t('run.bookmarks.removed'), async () => {
    await deps.add(existing.run_id, existing.log_offset, existing.side, existing.label)
    await deps.reload()
  })
}
