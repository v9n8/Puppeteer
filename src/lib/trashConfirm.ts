// When a move to the Trash asks first. The toast's Undo restores the row, not a
// process, so a delete asks only when Undo can't put everything back.
// Pure: no Vue, Tauri or `@/` imports, so `node --test` can load it.

/** True when the delete should ask first: something in it runs (a count or a flag), or no Undo toast follows. */
export function trashAsksFirst(running: boolean | number, hasUndo = true): boolean {
  return Boolean(running) || !hasUndo
}

/** How many live Sessions of the Project are running now. */
export function runningSessionCount(live: Iterable<{ projectId: string; status: string }>, projectId: string): number {
  let n = 0
  for (const s of live) {
    if (s.projectId === projectId && s.status === 'running') n += 1
  }
  return n
}
