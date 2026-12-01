// ⌘F hits of the whole log in the live pane. The live copy may not hold the
// log's older part (seeded on resume, opened mid-run), so the find bar lists
// hits from the log on disk (useRunLog's search) while older records are
// unloaded. Picking one pages the copy back until the hit's record is in
// (useLivePaging `showLiveFrom`), lands on its prompt and makes the first
// match from there the current one. Records appended while searching do not
// move older offsets; the newest are on screen, where the bar finds them.

import { nextTick } from 'vue'
import type { RunLogHit } from '@/stores/runs'
import { turnAtOffset } from '@/lib/turnPosition'
import type { RunSessionCore } from './useRunSessionCore'
import type { RunLog } from './useRunLog'

export function useLiveLogFind(core: RunSessionCore, log: RunLog) {
  async function jumpToLiveHit(hit: RunLogHit) {
    const runId = core.currentRunId.value
    if (log.isViewingHistory.value || !runId) return
    const loaded = await log.showLiveFrom(hit.offset)
    if (core.currentRunId.value !== runId || log.isViewingHistory.value) return
    await nextTick()
    await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))
    const turns = log.navTurns.value
    const n = loaded ? turnAtOffset(turns.map((t) => t.offset), hit.offset) : null
    if (n === null) {
      log.runFind.refresh()
      return
    }
    await log.jumpToSessionTurn(n - 1)
    // The loaded prompts are the session's last ones (a live copy reaches the end).
    const prompts = log.outputEl.value?.querySelectorAll('[data-user-turn]') ?? []
    const prompt = prompts[prompts.length - (turns.length - (n - 1))]
    if (prompt) log.runFind.refreshFrom(prompt)
    else log.runFind.refresh()
  }

  return { jumpToLiveHit }
}

export type LiveLogFind = ReturnType<typeof useLiveLogFind>
