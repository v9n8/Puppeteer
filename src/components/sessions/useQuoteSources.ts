// Where a quote taken from the session log comes from, and leading its card
// back there (UX-29), the user's own prompts included (UX-145). Created by
// useRunLog, which owns the log state this reads.
//
// A quote of an assistant message goes to the message by its id. A prompt
// record has no id, so a quote of one is anchored like a bookmark: by the byte
// offset of the prompt's record in the run log, found through the
// whole-session scan of the prompts (`sessionTurns`); its jump reuses the turn
// navigator's (it pages the history window or the live copy to the prompt).
// A quote still in the composer has no log offset: on the jump, its message is
// located in the log first.

import { nextTick, shallowRef, type Ref } from 'vue'
import {
  QUOTE_PROMPT_ATTR, QUOTE_REVEAL_EVENT, flashQuoteSource, quoteRangeIn, quoteSourceIn,
} from '@/lib/quoteAnchor'
import { promptsBefore } from '@/lib/turnPosition'
import { entryOrTextQuote, promptQuote, type DraftQuote, type RunQuote } from '@/lib/quote'
import { locateQuoteSource } from '@/lib/quoteLocate'
import type { PromptAnchor, QuoteAnchor } from '@/lib/quoteAnchor'
import type { RunSessionCore } from './useRunSessionCore'

/** The log state the jump reads, and the moves it makes there. */
export interface QuoteSourceLog {
  shownHasMessage: (id: string) => boolean
  isViewingHistory: Ref<boolean>
  historyHasStream: Ref<boolean>
  /** Session-prompt index of the first loaded prompt while the window sits mid-file. */
  firstLoadedSeq: Ref<number>
  navTurns: Ref<readonly { offset?: number }[]>
  sessionTurns: Ref<readonly { offset: number }[]>
  promptTurns: Ref<readonly { entryIndex: number }[]>
  /** Session-prompt index of the first loaded prompt. */
  loadedTurnOffset: Ref<number>
  turnScrollEl: Ref<HTMLElement | null>
  stickToBottom: Ref<boolean>
  jumpToHistoryOffset: (offset: number) => Promise<void>
  /** The session prompt the loaded entry `promptAt` is, checked against the scan. */
  turnAnchor: (promptAt: number) => { turn: { offset: number } } | null
  loadSessionTurns: (runId: string) => Promise<void>
  jumpToSessionTurn: (seq: number) => Promise<void>
}

export function useQuoteSources(core: Pick<RunSessionCore, 't' | 'toast' | 'currentRunId' | 'runsStore'>, log: QuoteSourceLog) {
  const { t, toast, currentRunId, runsStore } = core

  // Opens the folded block a jumped-to message sits in (StreamLog).
  const quoteReveal = shallowRef<{ id: string; seq: number } | null>(null)
  let quoteRevealSeq = 0

  const sourceGone = () => toast.error(t('streamLog.quotes.sourceGone'))

  // The session whose located jump is running: a repeat click there is dropped,
  // so at most one window load lands. Keyed by run, so a scan left running in
  // the session switched from does not block jumps in this one.
  let locating: string | null = null

  /**
   * Scroll to what a card quotes and highlight exactly that range. The history
   * pane loads the window holding its message first (one read, like a ⌘F hit);
   * the live pane shows what it has.
   */
  async function jumpToQuote(q: RunQuote) {
    if (q.kind === 'prompt') return jumpToPromptQuote(q)
    const id = q.kind === 'entry' ? q.source_entry_id : null
    if (!id) return
    const runId = currentRunId.value
    const canLoad = () => log.isViewingHistory.value && log.historyHasStream.value
    let offset = q.source_offset
    // A draft quote has no log offset: ask the log where its message starts.
    const lookUp = offset === null && !!q.pending && !log.shownHasMessage(id) && canLoad()
    if (lookUp && (!runId || locating === runId)) return
    if (lookUp) locating = runId
    try {
      if (lookUp) {
        const found = await locateQuoteSource(q, runId!, (r, m) => runsStore.locateRunMessage(r, m),
          () => currentRunId.value === runId && canLoad())
        if (found.status === 'stale') return
        if (found.status === 'gone') return sourceGone()
        offset = found.offset
      }
      if (!log.shownHasMessage(id) && canLoad() && offset !== null) {
        log.firstLoadedSeq.value = promptsBefore(log.navTurns.value.map((t) => t.offset), offset)
        await log.jumpToHistoryOffset(offset)
        // Went live meanwhile: stop without a word.
        if (!log.isViewingHistory.value) return
      }
      if (currentRunId.value !== runId) return
      if (!log.shownHasMessage(id)) {
        toast.error(t(log.isViewingHistory.value || offset === null ? 'streamLog.quotes.sourceGone' : 'streamLog.quotes.notLoaded'))
        return
      }
      quoteReveal.value = { id, seq: ++quoteRevealSeq }
      await nextTick()
      await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))
      const root = log.turnScrollEl.value
      const found = root && quoteSourceIn(root, { ...q, source_entry_id: id })
      if (!found) return
      // Reading back up: the next streamed chunk must not pull the reader down.
      if (!log.isViewingHistory.value) log.stickToBottom.value = false
      flashQuoteSource(found.host, found.range)
    } finally {
      if (lookUp && locating === runId) locating = null
    }
  }

  /**
   * The draft quote of text selected in run `runId`'s log: anchored to the
   * message or the prompt it was taken from. A prompt is found by its record
   * in the scan of the log, scanned again for one sent since; when it still
   * isn't there, the quote is plain text.
   */
  async function selectionQuote(
    runId: string,
    text: string,
    anchor: QuoteAnchor | PromptAnchor | null | undefined,
    note?: string,
  ): Promise<DraftQuote> {
    const id = crypto.randomUUID()
    if (!anchor || !('promptAt' in anchor)) return entryOrTextQuote(id, text, runId, anchor, note)
    let at = log.turnAnchor(anchor.promptAt)
    if (!at) {
      await log.loadSessionTurns(runId)
      at = log.turnAnchor(anchor.promptAt)
    }
    return at ? promptQuote(id, text, runId, at.turn.offset, anchor, note) : entryOrTextQuote(id, text, runId, null, note)
  }

  function seqOf(offset: number): number {
    return log.sessionTurns.value.findIndex((t) => t.offset === offset)
  }

  /**
   * Bring the quoted prompt into view and highlight the quote. Only the quoted
   * text proves the prompt is the one quoted (a Rewind then a new prompt can
   * start at the same offset), so a text that no longer fits says the source
   * is gone instead of marking another prompt.
   */
  async function jumpToPromptQuote(q: RunQuote) {
    const offset = q.prompt_offset
    const runId = currentRunId.value
    if (offset == null || !runId) return
    let seq = seqOf(offset)
    if (seq < 0) {
      await log.loadSessionTurns(runId)
      seq = seqOf(offset)
    }
    if (currentRunId.value !== runId) return
    if (seq < 0) return sourceGone()
    await log.jumpToSessionTurn(seq)
    if (currentRunId.value !== runId) return
    const turn = log.promptTurns.value[seq - log.loadedTurnOffset.value]
    const host = turn && log.turnScrollEl.value?.querySelector(`[${QUOTE_PROMPT_ATTR}="${turn.entryIndex}"]`)
    if (!host) return sourceGone()
    // A long older prompt is cut to a few lines: open it so the range shows.
    host.dispatchEvent(new CustomEvent(QUOTE_REVEAL_EVENT, { bubbles: true }))
    await nextTick()
    const range = quoteRangeIn(host, q.start_offset ?? 0, q.end_offset ?? 0, q.excerpt)
    if (!range) return sourceGone()
    if (!log.isViewingHistory.value) log.stickToBottom.value = false
    flashQuoteSource(host, range)
  }

  return { quoteReveal, jumpToQuote, selectionQuote }
}
