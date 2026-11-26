// Which finished Sessions the user has not opened yet: the History rows' dot and
// the macOS Dock badge (CA-40). Same rule as the Running screen's "just
// finished, not seen yet" row (lib/runningSessions `unseen`). In memory only:
// `notifyDone` lives in stores/liveRuns and is gone when the app quits.
// Pure: no Vue, Tauri or `@/` imports, so `node --test` can load it.

/** The slice of a live session this module reads (stores/liveRuns `LiveSession`). */
export interface UnseenLiveLike {
  runId: string
  status: string
  permissionQueue: readonly unknown[]
  notifyDone: boolean
}

/** The slice of a run record this module reads (stores/runs `RunRecord`). */
export interface UnseenMetaLike {
  conductor_run_id?: string | null
}

/**
 * True when the run finished and its finish is still unread: `notifyDone` is set
 * when the run ends and cleared by `markSeen` on opening it. A run still going or
 * still asking for a permission is not "done", and a worker never counts: its
 * conductor reports for it.
 */
export function isUnseenDone(
  s: UnseenLiveLike,
  meta: { get(id: string): UnseenMetaLike | undefined },
): boolean {
  return (
    s.notifyDone &&
    s.status !== 'running' &&
    s.permissionQueue.length === 0 &&
    !meta.get(s.runId)?.conductor_run_id
  )
}

/**
 * Ids of every finished, not-yet-opened run. A conductor whose own turn ended
 * while one of its workers still runs or waits is still at work, so it is left
 * out until the workers are done (as on the Running screen).
 */
export function unseenRunIds(
  live: Iterable<UnseenLiveLike>,
  meta: { get(id: string): UnseenMetaLike | undefined },
): Set<string> {
  const out = new Set<string>()
  const busyConductors = new Set<string>()
  for (const s of live) {
    if (isUnseenDone(s, meta)) out.add(s.runId)
    const parent = meta.get(s.runId)?.conductor_run_id
    if (parent && (s.status === 'running' || s.permissionQueue.length > 0)) busyConductors.add(parent)
  }
  for (const id of busyConductors) out.delete(id)
  return out
}

/**
 * Live sessions of a project, to drop when the project goes to the Trash: a
 * trashed run has no History row left to open, so its finish must stop counting.
 * Trashing a project is refused while one of its runs is active, so none of
 * these is still streaming.
 */
export function liveRunIdsOfProject(
  live: Iterable<{ runId: string; projectId: string }>,
  projectId: string,
): string[] {
  const out: string[] = []
  for (const s of live) if (s.projectId === projectId) out.push(s.runId)
  return out
}
