// Re-reading the on-screen run from disk: on window focus, on `sessions:changed`
// (turns added from the claude CLI / VS Code) and after the rail's Sync. The
// re-read swaps a history pane's window for the log's tail, but the prompt list
// (`loadSessionTurns`) was read when the run was opened: without the new prompts
// the navigator, "Lượt n", bookmarks and the saved position number the tail as
// older prompts. So once the window was swapped the prompts are read again; an
// unchanged log, a live pane or a run switched away from reads nothing.
import type { RunSessionCore } from './useRunSessionCore'
import type { RunLog } from './useRunLog'

type Core = Pick<RunSessionCore, 'currentRunId' | 'live'>
type Log = Pick<RunLog, 'loadRunLog' | 'loadSessionTurns' | 'historyEntries' | 'historyHasStream' | 'viewingLogRunId'>

export function useViewedRunRefresh(core: Core, log: Log) {
  // The windows the prompts were already read for: a focus and a `sessions:changed`
  // re-read that land together read them once. Weak, so a swapped-out window is not kept alive.
  const rescanned = new WeakSet<object>()

  // `force` = the on-disk transcript actually changed (the sessions:changed file
  // watcher fired, or Sync mirrored new turns), so we must re-read even a run we
  // hold live in memory. A plain window refocus passes force=false: it must NOT
  // blank + re-render the viewed run (that was the visible "flash" on every
  // refocus). loadRunLog then keeps a live session on screen as-is, and for a
  // history view re-reads but no-ops when the content is byte-identical. A
  // running session's live stream owns its log.
  async function refreshViewedRun(force = false) {
    const id = core.currentRunId.value
    if (!id || core.live.get(id)?.status === 'running') return
    const before = log.historyEntries.value
    await log.loadRunLog(id, { preferDisk: true, force })
    const after = log.historyEntries.value
    if (after === before || rescanned.has(after) || !log.historyHasStream.value
      || core.currentRunId.value !== id || log.viewingLogRunId.value !== id) return
    rescanned.add(after)
    await log.loadSessionTurns(id)
  }

  return { refreshViewedRun }
}

export type ViewedRunRefresh = ReturnType<typeof useViewedRunRefresh>
