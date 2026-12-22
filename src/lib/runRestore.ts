// Undo of "move to Trash": restore the runs, then refresh only what is on screen.
// Kept free of stores and IPC (they come in as `deps`) so the rules can be unit-tested.

export interface RestoreItem {
  id: string
  projectId: string
}

export interface RestoreDeps {
  restore: (runId: string) => Promise<void>
  /** The Project whose runs the runs store holds right now (null: none). */
  loadedProjectId: () => string | null
  refetchRuns: (projectId: string) => Promise<unknown>
  reloadUnread: () => Promise<unknown>
}

export interface RestoreResult {
  restored: string[]
  failed: number
  /** The first rejection, for a single-run Undo to show. */
  firstError: unknown
}

/**
 * Restore every item (a failure does not stop the rest), then refresh once. The runs store is
 * re-read only when it holds the Project of a restored run: the Board lists every Project, and
 * `fetchRuns` of another one would swap the History list under the user.
 */
export async function restoreRuns(items: RestoreItem[], deps: RestoreDeps): Promise<RestoreResult> {
  const restored: RestoreItem[] = []
  let failed = 0
  let firstError: unknown = null
  for (const item of items) {
    try {
      await deps.restore(item.id)
      restored.push(item)
    } catch (e) {
      if (failed === 0) firstError = e
      failed += 1
    }
  }
  if (restored.length > 0) {
    const loaded = deps.loadedProjectId()
    const refetch = loaded !== null && restored.some((r) => r.projectId === loaded) ? deps.refetchRuns(loaded) : null
    // The runs are back already: a failed refresh must not turn the Undo into a failure.
    try {
      await Promise.all([refetch, deps.reloadUnread()])
    } catch (e) {
      console.warn('[runRestore] refresh after restore failed', e)
    }
  }
  return { restored: restored.map((r) => r.id), failed, firstError }
}
