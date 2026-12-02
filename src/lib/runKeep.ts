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

function isHeld(run: KeepableRun): boolean {
  return !!run.pinned || !!run.protected || !!run.archived_at
}

/**
 * The runs a bulk cleanup keeps: running, pinned, protected or archived ones, and the
 * whole tree around a held one (trashing a conductor takes its workers along).
 */
export function keptByClearAll<T extends KeepableRun>(runs: readonly T[]): T[] {
  const held = runs.filter(isHeld)
  const heldIds = new Set(held.map(r => r.id))
  const withHeldWorker = new Set(held.map(r => r.conductor_run_id).filter(id => id != null))
  return runs.filter(
    r =>
      r.status === 'running' ||
      heldIds.has(r.id) ||
      withHeldWorker.has(r.id) ||
      (r.conductor_run_id != null && heldIds.has(r.conductor_run_id)),
  )
}
