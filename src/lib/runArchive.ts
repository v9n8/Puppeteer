// Archived sessions (CA-08): pure helpers behind the History's "Archived (n)" view,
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

/** `live`: History as usual, archived sessions left out · `archived`: only those. */
export type ArchiveView = 'live' | 'archived'

export function isArchived(run: { archived_at?: string | null }): boolean {
  return !!run.archived_at
}

/** The runs `view` shows. */
export function filterByArchive<T extends ArchivableRun>(runs: readonly T[], view: ArchiveView): T[] {
  const want = view === 'archived'
  return runs.filter((r) => isArchived(r) === want)
}

/** Archived sessions as History would list them: workers are left out. */
export function archivedCount(runs: readonly ArchivableRun[]): number {
  return runs.filter((r) => isArchived(r) && !r.conductor_run_id).length
}

/** Set `archivedAt` on the records among `records` whose id is in `ids`. */
export function applyArchived(records: Iterable<ArchivableRun>, ids: readonly string[], archivedAt: string | null): void {
  const wanted = new Set(ids)
  for (const r of records) {
    if (wanted.has(r.id)) r.archived_at = archivedAt
  }
}
