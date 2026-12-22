// Which finished in-memory sessions the liveRuns store reclaims, and the
// transcript reset it writes. Pure, so `node --test` covers every rule; the
// store builds the views and applies the result.

/**
 * Cap on `outputLines` (the raw stdout/stderr view). These are kept in ADDITION
 * to `entries` — the same line is pushed to both — so an uncapped run holds the
 * whole transcript twice in the heap. The raw view is a debugging aid where only
 * the recent tail matters; the full text is always on disk in the run log.
 */
export const MAX_OUTPUT_LINES = 2000
/** Trim in chunks so a long run doesn't pay an array copy on every single line. */
export const OUTPUT_TRIM_SLACK = 500

export const TERMINAL_STATUSES = new Set(['done', 'failed', 'cancelled'])

/** What eviction needs to know about one session (built by the store). */
export interface EvictionView {
  runId: string
  status: string
  /** `permissionQueue.length` */
  pendingPermissions: number
  /** `notifyDone`: finished and not read yet */
  unread: boolean
  /** Has `doneCallbacks` */
  subscribed: boolean
  /** In `activeRunIds`: the backend reported it live */
  backendLive: boolean
  /** `entriesDropped` */
  dropped: boolean
  /** Shown by a mounted run view: released under the reader, its pane would reload and lose its place */
  onScreen: boolean
  /** LRU clock (`lastTouched`), 0 when unknown */
  touched: number
}

/**
 * Reclaim finished sessions past `max` that still hold a transcript.
 *
 * Never reclaimed, because each means something still depends on the memory:
 *  - status is not terminal — it is still accumulating output;
 *  - a permission is pending — dropping it would strand a prompt the user can
 *    never answer (terminal + pending is abnormal, but possible);
 *  - it has `doneCallbacks` — a subscriber keeps them across turns on purpose;
 *    evicting would break its relay mid-conversation;
 *  - the backend reports it live — a resumed run (e.g. a conductor follow-up)
 *    can carry a stale terminal status, and evicting drops the listener that
 *    answers its permission prompts.
 * A session on screen keeps its transcript and is not counted. Otherwise, oldest first: an unread one only loses its transcript (`drop`; the
 * unread mark and metadata stay, opening it reads the log), a read one goes
 * (`discard`). A dropped one holds nothing and is not counted: it is left alone
 * while unread and discarded once read (here, in another window or the phone).
 */
export function planEviction(views: readonly EvictionView[], max: number): { drop: string[]; discard: string[] } {
  const drop: string[] = []
  const discard: string[] = []
  const holders: EvictionView[] = []
  for (const v of views) {
    if (!TERMINAL_STATUSES.has(v.status) || v.pendingPermissions || v.subscribed || v.backendLive) continue
    if (!v.dropped) {
      if (!v.onScreen) holders.push(v)
    } else if (!v.unread) discard.push(v.runId)
  }
  holders.sort((a, b) => a.touched - b.touched)
  for (const v of holders.slice(0, Math.max(0, holders.length - max))) {
    if (v.unread) drop.push(v.runId)
    else discard.push(v.runId)
  }
  return { drop, discard }
}

/** The kept tail once `lines` passed the cap plus slack, else null. Never mutates `lines`. */
export function trimOutputLines<T>(lines: readonly T[]): T[] | null {
  return lines.length > MAX_OUTPUT_LINES + OUTPUT_TRIM_SLACK ? lines.slice(-MAX_OUTPUT_LINES) : null
}

/**
 * The fields a transcript reset writes besides `outputLines` (the store swaps in
 * a shallow array); everything else on the session (status, unread mark,
 * `endReason`, `codexContext`, model, paging…) is kept by a drop. A revive starts
 * a clean copy: `paging: null` makes it join the log tail, so earlier turns show from disk.
 */
export function transcriptReset(dropped: boolean): {
  entries: never[]; entriesDropped: boolean; hasStreamEvents?: false; paging?: null
} {
  return dropped
    ? { entries: [], entriesDropped: true }
    : { entries: [], entriesDropped: false, hasStreamEvents: false, paging: null }
}

/**
 * The run the view must reload, or null. `droppedId`: the on-screen run when
 * its session is dropped (opened from the log), else null; `was`: its previous
 * value. Revived by a new turn while on screen (same run, session kept) → back
 * to live. A session on screen is never dropped, so nothing else reloads.
 */
export function droppedViewReload(
  droppedId: string | null, was: string | null | undefined, current: string | null, hasSession: boolean,
): string | null {
  return !droppedId && was && was === current && hasSession ? was : null
}
