// Which finished Sessions the user has not read yet: the History rows' dot and
// bold title, the macOS Dock badge (CA-40, UX-106). Same rule as the Running
// screen's "just finished, not seen yet" row (lib/runningSessions `unseen`).
// The mark itself is `runs.unread_at`, kept in the database (stores/unreadRuns):
// it survives a restart, so a run need not be live to count.
// Pure: no Vue, Tauri or `@/` imports, so `node --test` can load it.

/** The slice of a live session this module reads (stores/liveRuns `LiveSession`). */
export interface UnseenLiveLike {
  runId: string
  status: string
  permissionQueue: readonly unknown[]
}

/** The slice of a run record this module reads (stores/runs `RunRecord`). */
export interface UnseenMetaLike {
  conductor_run_id?: string | null
  status?: string
  /** Archived (put away): not counted while it stays so; its mark is kept (FX-19). */
  archived_at?: string | null
}

type Lookup<T> = { get(id: string): T | undefined }
type LiveMap = Lookup<UnseenLiveLike> & { values(): Iterable<UnseenLiveLike> }
/** The unread run ids: a Set, or the store's id → `unread_at` map. */
type UnreadIds = { has(id: string): boolean; keys(): Iterable<string> }

/** Still at work: running, or asking the user for a permission / an answer. */
function isBusy(s: UnseenLiveLike): boolean {
  return s.status === 'running' || s.permissionQueue.length > 0
}

/**
 * True when the run finished and is still unread. A run still going or still
 * asking for a permission is not "done" (its record's status stands in when it
 * is not live), a worker never counts (its conductor reports for it), nor does
 * an archived run (History hides it; un-archiving brings it back, FX-19), a
 * conductor whose worker still runs or waits is still at work, and a run this
 * window neither streams nor lists (one in the Trash) has no row to show it.
 */
export function isUnseenDone(
  runId: string,
  unread: { has(id: string): boolean },
  live: LiveMap,
  meta: Lookup<UnseenMetaLike>,
): boolean {
  if (!unread.has(runId)) return false
  const m = meta.get(runId)
  const s = live.get(runId)
  // Neither live nor listed: trashed (or never loaded), with no row to open.
  if ((!m && !s) || m?.conductor_run_id || m?.archived_at) return false
  if (s ? isBusy(s) : m?.status === 'running') return false
  for (const w of live.values()) {
    if (isBusy(w) && meta.get(w.runId)?.conductor_run_id === runId) return false
  }
  return true
}

/** Ids of every finished, unread run (see {@link isUnseenDone}). */
export function unseenRunIds(unread: UnreadIds, live: LiveMap, meta: Lookup<UnseenMetaLike>): Set<string> {
  const out = new Set<string>()
  for (const id of unread.keys()) if (isUnseenDone(id, unread, live, meta)) out.add(id)
  return out
}

/** How many unseen runs each project has: the number on its tab (UX-107). */
export function unseenCountsByProject(
  ids: Iterable<string>,
  projectOf: (runId: string) => string | undefined,
): Map<string, number> {
  const out = new Map<string, number>()
  for (const id of ids) {
    const p = projectOf(id)
    if (p) out.set(p, (out.get(p) ?? 0) + 1)
  }
  return out
}

/**
 * The unseen run to read next (UX-107): the one unread the longest, in any
 * project; `skip` (the run open now) is passed over. Same instant: by id, so
 * the order never wobbles.
 */
export function nextUnseenRunId(
  ids: Iterable<string>,
  unreadAt: Lookup<string>,
  skip?: string | null,
): string | null {
  let best: { id: string; at: string } | null = null
  for (const id of ids) {
    if (id === skip) continue
    const at = unreadAt.get(id) ?? ''
    if (!best || at < best.at || (at === best.at && id < best.id)) best = { id, at }
  }
  return best?.id ?? null
}

/**
 * History's "Unread" filter (UX-107): the unseen rows, and the one open now,
 * so reading it does not pull its row out from under the user.
 */
export function filterUnseen<T extends { id: string }>(
  runs: readonly T[],
  ids: { has(id: string): boolean },
  openRunId: string | null,
): T[] {
  return runs.filter((r) => ids.has(r.id) || r.id === openRunId)
}

/**
 * The run the user is looking at in this window: the one open here, while the
 * window is shown and has the focus. A run open in a hidden window, or behind
 * another app, is not being read.
 */
export function viewedRunId(
  openRunId: string | null | undefined,
  doc: { hidden: boolean; hasFocus(): boolean },
): string | null {
  return openRunId && !doc.hidden && doc.hasFocus() ? openRunId : null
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
