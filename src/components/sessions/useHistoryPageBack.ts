// Jumping to a prompt above the history pane's loaded window: the older part of
// the log is paged in above it instead of replacing it, so the newest records
// stay loaded and no "Show newer" appears — scrolling down from the landing
// reaches the end. Paging rules: lib/logPageBack. Created by useRunLog, which
// owns the history window; ⌘F hits and quote cards still load a fresh window at
// their offset (any point of a long log, one read).

import { nextTick, watch, type Ref } from 'vue'
import { parseStreamLogWindow, type StreamEntry } from '@/lib/streamEvents'
import { readBackTo } from '@/lib/logPageBack'
import type { useRunsStore } from '@/stores/runs'

/** The history window's state this reads and extends. */
export interface HistoryWindow {
  runId: Ref<string | null>
  entries: Ref<StreamEntry[]>
  cursor: Ref<number | null>
  hasMore: Ref<boolean>
  loadingMore: Ref<boolean>
  preambleModel: Ref<string | null>
  /** Session-prompt index of the first loaded prompt (read while the window sits mid-file). */
  firstSeq: Ref<number>
  el: Ref<HTMLDivElement | null>
}

export function useHistoryPageBack(
  runsStore: ReturnType<typeof useRunsStore>,
  h: HistoryWindow,
  /** Load a fresh window starting at a byte offset (the jump a ⌘F hit takes). */
  replaceAt: (offset: number) => Promise<void>,
) {
  /**
   * Make prompt `seq` (its record starts at byte `offset`) loaded. Above the
   * window: page back to it. Below a mid-file window, or when paging back
   * fails: load a fresh window there, so the jump still lands.
   */
  async function loadTurn(seq: number, offset: number) {
    const runId = h.runId.value
    if (!runId) return
    // A scroll-up read in flight puts its page in front when it lands: start
    // from there, or that page would go in front of a replaced window.
    await idle()
    const start = h.cursor.value
    if (h.runId.value !== runId) return
    if (start !== null && offset < start && (await prependTo(runId, start, offset))) return
    if (h.runId.value !== runId) return
    h.firstSeq.value = seq
    await replaceAt(offset)
  }

  function idle(): Promise<void> {
    if (!h.loadingMore.value) return Promise.resolve()
    return new Promise((resolve) => {
      const stop = watch(h.loadingMore, (busy) => {
        if (busy) return
        stop()
        resolve()
      })
    })
  }

  async function prependTo(runId: string, start: number, target: number): Promise<boolean> {
    h.loadingMore.value = true
    try {
      const r = await readBackTo(target, { cursor: start, hasMore: h.hasMore.value }, (before, limit) =>
        runsStore.getRunLogPage(runId, before, limit),
      )
      // Switched runs, or the window moved while reading (a refocus reload): the
      // pages no longer join what is on screen.
      if (h.runId.value !== runId || h.cursor.value !== start) return false
      if (r.stop !== 'loaded' && r.stop !== 'start') {
        console.warn('[useHistoryPageBack] paging back stopped', runId, r.stop, r.pages, r.error)
        return false
      }
      const parsed = parseStreamLogWindow(r.records, { seedModel: h.preambleModel.value })
      // Older entries push the content down: move the scroll by the height they
      // add so the reader's spot holds until the caller scrolls to the target.
      const el = h.el.value
      const beforeHeight = el?.scrollHeight ?? 0
      const beforeTop = el?.scrollTop ?? 0
      h.entries.value = [...parsed.entries, ...h.entries.value]
      h.cursor.value = r.cursor
      h.hasMore.value = r.hasMore
      const added = parsed.entries.reduce((n, e) => n + (e.kind === 'user' ? 1 : 0), 0)
      h.firstSeq.value = Math.max(0, h.firstSeq.value - added)
      await nextTick()
      const after = h.el.value
      if (after) after.scrollTop = beforeTop + (after.scrollHeight - beforeHeight)
      return true
    } finally {
      h.loadingMore.value = false
    }
  }

  return { loadTurn }
}
