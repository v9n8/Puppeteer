// Archived sessions (CA-08): pure helpers behind the History's Archive tab (UX-170),
// the Board and the records the runs store keeps. The backend stamps
// `runs.archived_at` (commands/run_archive.rs); every screen filters on it.

/** Sent by the backend when a message to an archived session brought it back. */
export const RUN_UNARCHIVED_EVENT = 'run:unarchived'
/** Sent by the backend when the auto-archive (CA-38) archived sessions; an {@link ArchiveOutcome}. */
export const RUN_ARCHIVED_EVENT = 'run:archived'

export interface RunUnarchivedPayload {
  run_id: string
  run_ids: string[]
}

/** What `set_run_archived` changed: the session and the workers that moved with it. */
export interface ArchiveOutcome {
  run_ids: string[]
  archived_at: string | null
}

interface ArchivableRun {
  id: string
  archived_at?: string | null
  conductor_run_id?: string | null
}

/**
 * `live`: History as usual, archived and snoozed sessions left out · `archived`: only
 * archived ones · `snoozed`: only snoozed ones not archived (TU-11).
 */
export type ArchiveView = 'live' | 'archived' | 'snoozed'

/** Whether a run is snoozed now (the snoozed-runs store's word); none by default. */
export type SnoozedRule = (run: ArchivableRun) => boolean

const noneSnoozed: SnoozedRule = () => false

function viewOf(run: ArchivableRun, isSnoozed: SnoozedRule): ArchiveView {
  if (isArchived(run)) return 'archived'
  return isSnoozed(run) ? 'snoozed' : 'live'
}

export function isArchived(run: { archived_at?: string | null }): boolean {
  return !!run.archived_at
}

/** The runs `view` shows. */
export function filterByArchive<T extends ArchivableRun>(
  runs: readonly T[],
  view: ArchiveView,
  isSnoozed: SnoozedRule = noneSnoozed,
): T[] {
  return runs.filter((r) => viewOf(r, isSnoozed) === view)
}

/** Sessions on each side, as History would list them: workers are left out. */
export function archiveSideCounts(
  runs: readonly ArchivableRun[],
  isSnoozed: SnoozedRule = noneSnoozed,
): Record<ArchiveView, number> {
  const counts = { live: 0, archived: 0, snoozed: 0 }
  for (const r of runs) {
    if (!r.conductor_run_id) counts[viewOf(r, isSnoozed)] += 1
  }
  return counts
}

/**
 * The tab History moves to when `view` has no session left (the last one archived,
 * snoozed or brought back): History if it has some, else the first other tab that
 * has some; else `view` itself.
 */
export function fallbackArchiveView(view: ArchiveView, counts: Record<ArchiveView, number>): ArchiveView {
  if ((counts[view] ?? 0) > 0) return view
  const order: ArchiveView[] = ['live', 'archived', 'snoozed']
  return order.find((v) => v !== view && (counts[v] ?? 0) > 0) ?? view
}

/** Set `archivedAt` on the records among `records` whose id is in `ids`. */
export function applyArchived(records: Iterable<ArchivableRun>, ids: readonly string[], archivedAt: string | null): void {
  const wanted = new Set(ids)
  for (const r of records) {
    if (wanted.has(r.id)) r.archived_at = archivedAt
  }
}
