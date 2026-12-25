// Deleting threads moves them to the Trash: no confirm, a "Moved to the Trash ·
// Undo" toast instead, whose Undo restores them.

export interface ThreadTrashDeps {
  /** The delete command (it moves the threads to the Trash). */
  remove(ids: string[]): Promise<void>
  /** Takes one thread out of the Trash. */
  restore(id: string): Promise<unknown>
  movedToTrash(name: string, undo: () => Promise<unknown>): unknown
  movedToTrashMany(count: number, undo: () => Promise<unknown>): unknown
}

/** Moves `items` to the Trash, then shows the toast. A failed delete throws and shows no toast. */
export async function trashThreads(items: { id: string; name: string }[], deps: ThreadTrashDeps): Promise<void> {
  if (!items.length) return
  const ids = items.map((i) => i.id)
  await deps.remove(ids)
  if (items.length === 1) {
    deps.movedToTrash(items[0].name, () => deps.restore(items[0].id))
    return
  }
  deps.movedToTrashMany(items.length, async () => {
    for (const id of ids) await deps.restore(id)
  })
}
