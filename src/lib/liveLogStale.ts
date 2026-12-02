// Finished runs whose log file gained records after their in-memory session
// stopped listening (CO-27): the conductor's result cards, written straight
// into the file of a conductor that has exited (`sessions:changed`). Opening
// such a run must read the file, or the cards stay hidden until the in-memory
// copy is evicted or the app restarts. A running session is still fed live
// events, so it keeps its live view.

const stale = new Set<string>()

/** The log file of `runId` has records its in-memory session lacks. */
export function markLiveLogStale(runId: string): void {
  stale.add(runId)
}

/**
 * Whether opening `runId` shows its in-memory session rather than the file:
 * only while it is running, or when neither a forced reload nor a newer file
 * calls for the disk.
 */
export function showsLiveSession(live: { status: string } | undefined, force: boolean, runId: string): boolean {
  if (!live) return false
  return live.status === 'running' || !(force || stale.has(runId))
}
