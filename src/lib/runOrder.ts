// History list order. Background refreshes keep the rows where they are so the
// list doesn't jump while the user reads; a run that starts a turn (on any
// path) moves to the top. Pure, tested in __tests__/runOrder.test.mjs.

interface Ordered {
  id: string
  pinned: boolean
  created_at: string
  started_at?: string | null
  finished_at?: string | null
  last_activity_at?: string | null
}

/**
 * The timestamp the History list sorts and labels by. Mirrors the backend's
 * COALESCE so a record from an endpoint that doesn't compute it still lands in
 * the right place instead of falling back to the epoch.
 */
export function runActivityAt(run: Ordered): string {
  return run.last_activity_at ?? run.finished_at ?? run.started_at ?? run.created_at
}

/** History order, same as the backend: pinned first, then last activity desc. */
export function compareRuns(a: Ordered, b: Ordered): number {
  if (a.pinned !== b.pinned) return a.pinned ? -1 : 1
  return runActivityAt(b).localeCompare(runActivityAt(a))
}

/**
 * Take `list`'s data in `current`'s row order. Rows new to the list are slotted
 * in at their sorted position; rows missing from `list` drop out.
 */
export function mergeKeepingOrder<T extends Ordered>(current: T[], list: T[]): T[] {
  const byId = new Map(list.map(r => [r.id, r]))
  const merged = current.flatMap(r => byId.get(r.id) ?? [])
  const known = new Set(merged.map(r => r.id))
  for (const r of list) {
    if (known.has(r.id)) continue
    const at = merged.findIndex(x => compareRuns(r, x) < 0)
    merged.splice(at === -1 ? merged.length : at, 0, r)
  }
  return merged
}

/**
 * Stamp the run's activity at `now` and move that row alone to its sorted place
 * (the top, below pinned rows). The backend stamps the same thing, but only the
 * next `list_runs` would reveal it. Other rows stay put, even those a background
 * refresh left out of order.
 */
export function touchRunOrder<T extends Ordered>(
  runs: T[],
  runMeta: Map<string, Ordered>,
  runId: string,
  now: string,
): void {
  const from = runs.findIndex(r => r.id === runId)
  if (from !== -1) {
    const [run] = runs.splice(from, 1)
    run.last_activity_at = now
    const at = runs.findIndex(x => compareRuns(run, x) < 0)
    runs.splice(at === -1 ? runs.length : at, 0, run)
  }
  const cached = runMeta.get(runId)
  if (cached) cached.last_activity_at = now
}
