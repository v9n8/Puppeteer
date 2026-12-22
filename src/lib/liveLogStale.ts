// Finished runs whose log file gained records after their in-memory session
// stopped listening (CO-27): the conductor's result cards, written straight
// into the file of a conductor that has exited (`sessions:changed`). Opening
// such a run must read the file, or the cards stay hidden until the in-memory
// copy is evicted or the app restarts. A running session is still fed live
// events, so it keeps its live view.
//
// Marked app-wide (CO-35), not by the session view: the in-memory sessions
// live in a global store, while the view listens only while it is mounted
// and only to its own project's runs. A conductor of another project, or one
// that ended while another screen was open, was never marked.

import { listen } from '@tauri-apps/api/event'

const stale = new Set<string>()

/** The log file of `runId` has records its in-memory session lacks. */
export function markLiveLogStale(runId: string): void {
  stale.add(runId)
}

type ListenSessionsChanged = (
  event: string,
  handler: (e: { payload: { run_id?: string } | undefined }) => void,
) => Promise<unknown>

/** Marks every run `sessions:changed` names, whatever its project. Once per window (main.ts). */
export function installLiveLogStaleWatch(on: ListenSessionsChanged = listen): void {
  on('sessions:changed', (e) => {
    if (e.payload?.run_id) markLiveLogStale(e.payload.run_id)
  }).catch(() => {
    /* outside the Tauri shell */
  })
}

/**
 * Whether opening `runId` shows its in-memory session rather than the file:
 * only while it is running, or when neither a forced reload nor a newer file
 * calls for the disk. A "no" means the caller reads the file now, so the mark
 * is used up: later opens show the in-memory session again. A session whose
 * transcript was released (lib/liveEviction) holds nothing to show: the file.
 */
export function showsLiveSession(
  live: { status: string; entriesDropped?: boolean } | undefined, force: boolean, runId: string,
): boolean {
  const shows = !!live && !live.entriesDropped && (live.status === 'running' || !(force || stale.has(runId)))
  if (!shows) {
    stale.delete(runId)
    // Tauri hands an event to every listener of a window in one go, in no set
    // order (CO-40): the view's reload of the run it shows can come before the
    // watch marks that run for the same event. The file is read after both, so
    // that mark is used up too, once they have all run.
    queueMicrotask(() => stale.delete(runId))
  }
  return shows
}
