// Reaching a quote's source in the live pane when its message is not loaded:
// the live copy may not hold the log's older part (seeded on resume, opened
// mid-run), so it is paged back to the message first and the view stays live.
// Free of Vue / `@/` imports so it can be unit-tested with `node --test`.

import type { RunQuote } from './quote'
import { locateQuoteSource } from './quoteLocate.ts'

type Flag = { readonly value: boolean }

/** The log pane's paging state, as useRunLog's refs hold it. */
export interface QuotePaneState {
  isViewingHistory: Flag
  historyHasMore: Flag
  historyHasMoreBelow: Flag
  liveHasMore: Flag
  /** The copy's first placement read counts: the button must not flash "gone" on open. */
  liveLoadingMore: Flag
}

/** Whether a quote's message, not on screen, may still be loaded into the pane shown. */
export function quoteSourceLoadable(p: QuotePaneState): boolean {
  return p.isViewingHistory.value
    ? p.historyHasMore.value || p.historyHasMoreBelow.value
    : p.liveHasMore.value || p.liveLoadingMore.value
}

export type LiveQuotePage = 'loaded' | 'gone' | 'stale'

/**
 * Page the live copy back until the quoted message's record is in. A sent
 * quote knows its offset; a draft one is located in the log first. `stillLive`
 * false after an await (session switched, history view entered) = stale: the
 * caller stops without a word.
 */
export async function pageLiveToQuote(q: RunQuote, runId: string, io: {
  locate: (runId: string, messageId: string) => Promise<number | null>
  showLiveFrom: (offset: number) => Promise<boolean>
  stillLive: () => boolean
}): Promise<LiveQuotePage> {
  let offset = q.source_offset
  if (offset === null) {
    if (!q.pending) return 'gone'
    const found = await locateQuoteSource(q, runId, io.locate, io.stillLive)
    if (found.status !== 'found') return found.status
    offset = found.offset
  } else if (q.run_id !== runId) return 'gone'
  const loaded = await io.showLiveFrom(offset)
  if (!io.stillLive()) return 'stale'
  if (loaded) return 'loaded'
  // useLivePaging logs only some of the ways a walk stops: say which quote it was for.
  console.warn('quote jump: paging the live copy back to the quoted message stopped', runId, q.source_entry_id, offset)
  return 'gone'
}

/** What the live quote jump reads and calls (useRunSessionCore, useRunLog). */
export interface LiveQuoteJumpDeps<R> {
  currentRunId: { readonly value: string | null }
  pane: QuotePaneState
  shownHasMessage: (id: string) => boolean
  locate: (runId: string, messageId: string) => Promise<number | null>
  showLiveFrom: (offset: number) => Promise<boolean>
  /** useRunLog's jump: reveal, scroll, flash, stop following the bottom; a message not shown is gone. */
  jumpToQuote: (q: RunQuote) => Promise<R>
  sourceGone: () => void
}

/**
 * The session's quote jump: an entry quote whose message the live copy may
 * still load is paged in first, then handed to useRunLog's jump. Anything else
 * (history view, prompt / file / text quotes, a message on screen, a copy
 * holding the whole log) goes straight to that jump.
 */
export function liveQuoteJumper<R>(d: LiveQuoteJumpDeps<R>): (q: RunQuote) => Promise<R | undefined> {
  // The session whose paged jump is running: a repeat click there is dropped,
  // so at most one walk runs. Keyed by run, so a walk left running in the
  // session switched from does not block jumps in this one.
  let paging: string | null = null

  return async function jumpToQuote(q: RunQuote) {
    const id = q.kind === 'entry' ? q.source_entry_id : null
    const runId = d.currentRunId.value
    const pageable = !d.pane.isViewingHistory.value && quoteSourceLoadable(d.pane)
    if (!id || !runId || !pageable || d.shownHasMessage(id)) return d.jumpToQuote(q)
    if (paging === runId) return
    paging = runId
    try {
      const page = await pageLiveToQuote(q, runId, {
        locate: d.locate,
        showLiveFrom: d.showLiveFrom,
        stillLive: () => d.currentRunId.value === runId && !d.pane.isViewingHistory.value,
      })
      if (page === 'stale') return
      if (page === 'gone') {
        d.sourceGone()
        return
      }
      return await d.jumpToQuote(q)
    } finally {
      if (paging === runId) paging = null
    }
  }
}
