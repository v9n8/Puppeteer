// A session pop-out tells the main window that it showed a run, so the main
// window's "finished, not seen yet" flag (History dot, Dock badge, Active runs
// dock) clears too: each window has its own liveRuns store, and only the main
// window's one feeds the badge.
// Pure on purpose: the Tauri `listen` / `emit` are passed in. Tested in
// __tests__/runSeen.test.mjs.

/** Global (not per run): sent by a session pop-out, handled by the main window. */
export const RUN_SEEN = 'run:seen'

export interface RunSeen {
  run_id: string
}

type Listen<U> = (event: string, handler: (e: { payload: RunSeen }) => void) => Promise<U>
type Emit = (event: string, payload: RunSeen) => Promise<unknown>

/** Main window: call `onSeen` for each run a pop-out showed. Resolves to `listen`'s unlisten. */
export function listenRunSeen<U>(listen: Listen<U>, onSeen: (runId: string) => void): Promise<U> {
  return listen(RUN_SEEN, (e) => {
    const runId = e.payload?.run_id
    if (runId) onSeen(runId)
  })
}

/** Session pop-out: report that `runId` is on screen. Best effort, like any badge. */
export function notifyRunSeen(emit: Emit, runId: string): Promise<unknown> {
  return emit(RUN_SEEN, { run_id: runId }).catch((e) => console.warn('[runSeen] emit failed', runId, e))
}
