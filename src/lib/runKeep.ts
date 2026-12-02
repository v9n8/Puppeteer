// What "Clear all sessions" keeps, mirroring the backend's `commands/run_keep.rs` so the
// list matches without a reload.

interface KeepableRun {
  id: string
  status: string
  pinned?: boolean
  protected?: boolean
  archived_at?: string | null
  conductor_run_id?: string | null
}

function holdsTree(run: KeepableRun): boolean {
  return run.status === 'running' || !!run.pinned || !!run.protected || !!run.archived_at
}

/**
 * The runs a bulk cleanup keeps: running, pinned, protected or archived ones, and every
 * member of their conductor/worker tree (trashing a conductor takes its workers along).
 * `runs` are the live (not trashed) runs, so a trashed member holds nothing.
 */
export function keptByClearAll<T extends KeepableRun>(runs: readonly T[]): T[] {
  const treeOf = (r: KeepableRun) => r.conductor_run_id ?? r.id
  const heldTrees = new Set(runs.filter(holdsTree).map(treeOf))
  return runs.filter(r => heldTrees.has(treeOf(r)))
}
