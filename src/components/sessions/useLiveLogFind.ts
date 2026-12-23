// ⌘F hits of the whole log in the live pane. The live copy may not hold the
// log's older part (seeded on resume, opened mid-run), so the find bar lists
// hits from the log on disk (useRunLog's search) while older records are
// unloaded. Picking one pages the copy back until the hit's record is in
// (useLivePaging `showLiveFrom`) and makes the first match from its prompt the
// current one. The prompt is found by counting the scanned prompts from the
// copy's start, not back from the scan's end: a resumed session gets prompts
// the scan (taken when the session was opened) does not have. Records appended
// while searching do not move older offsets; the newest are on screen, where
// the bar finds them. The list numbers a hit by the scanned prompts before it,
// and a prompt sent since the scan has no offset: when a hit may sit in one,
// the prompts are read again, once per run, prompt count and prompts awaiting their echo.

import { nextTick, watch } from 'vue'
import type { RunLogHit } from '@/stores/runs'
import { hasPromptAfter, hitsPastScan, loadedTurnAtOffset } from '@/lib/turnPosition'
import type { RunSessionCore } from './useRunSessionCore'
import type { RunLog } from './useRunLog'

export function useLiveLogFind(core: RunSessionCore, log: RunLog) {
  async function jumpToLiveHit(hit: RunLogHit) {
    const runId = core.currentRunId.value
    if (log.isViewingHistory.value || !runId) return
    const loaded = await log.showLiveFrom(hit.offset)
    const stale = () => core.currentRunId.value !== runId || log.isViewingHistory.value
    if (stale()) return
    const start = log.liveCursor.value
    if (!loaded || start === null) {
      log.runFind.refresh()
      return
    }
    const offsets = () => log.navTurns.value.map((t) => t.offset)
    // Only prompts up to the hit count, so a scan missing one of those is read again.
    if (!hasPromptAfter(offsets(), hit.offset)) {
      await log.loadSessionTurns(runId)
      if (stale()) return
    }
    await nextTick()
    await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))
    const prompt = log.outputEl.value?.querySelectorAll('[data-user-turn]')[loadedTurnAtOffset(offsets(), start, hit.offset)]
    // An older hit: the next streamed chunk must not pull the reader back down.
    log.stickToBottom.value = false
    if (prompt) log.runFind.refreshFrom(prompt)
    else log.runFind.refresh()
  }

  // Once per run, list length and prompts awaiting their echo: searching again
  // with nothing sent or echoed reads nothing again. A sent prompt is listed at
  // once but may not be in the log until its echo comes, so a read before then
  // misses it; the echo allows one more.
  let scannedFor = ''
  watch(log.logHits, (hits) => {
    const runId = core.currentRunId.value
    if (log.isViewingHistory.value || !runId) return
    const unechoed = core.liveEntries.value.filter((e) => e.kind === 'user' && e.echoPending).length
    const key = `${runId}:${log.navTurns.value.length}:${unechoed}`
    if (key === scannedFor || !hitsPastScan(log.navTurns.value, hits.map((h) => h.offset))) return
    scannedFor = key
    void log.loadSessionTurns(runId)
  })

  return { jumpToLiveHit }
}

export type LiveLogFind = ReturnType<typeof useLiveLogFind>
