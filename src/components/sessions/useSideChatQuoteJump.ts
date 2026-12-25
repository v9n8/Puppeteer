// Leading a quote brought back from the side chat, above the main composer,
// or one above the side chat's own composer (SE-51), to the answer it was
// taken from: its tab is selected and the panel shown, then the quoted range
// flashes in the panel's log, as a jump in the session's own log does
// (useQuoteSources). Created by provideSideChat, which owns the panel state
// this reads.
import { computed, nextTick, shallowRef, type Ref } from 'vue'
import type { QuoteSideChats, RunQuote } from '@/lib/quote'
import { flashQuoteSource, quoteSourceIn } from '@/lib/quoteAnchor'
import { SIDE_CHAT_TAB_PANEL_ID, type SideChat } from '@/lib/sideChat'
import { revealSideChatTab } from '@/lib/sideChatNotify'
import type { SideChatState } from '@/stores/sideChats'
import type { RunSessionCore } from './useRunSessionCore'

export interface SideChatQuoteJumpDeps {
  state: Ref<SideChatState | null>
  /** The side chat of the tab the panel shows. */
  side: Ref<SideChat | null>
  /** The panel is in this window: the main one, or the side chat's own (a session pop-out has none). */
  panelHere: boolean
  /** The panel of a main session, its tabs listed on first use; null (the user told) when they could not be. */
  loadedOrToast: (mainRunId: string) => Promise<SideChatState | null>
  /** The read of the shown tab's log started last. */
  historyRead: () => Promise<void>
}

export function useSideChatQuoteJump(
  core: Pick<RunSessionCore, 't' | 'toast' | 'currentRunId' | 'isSessionWindow'>,
  deps: SideChatQuoteJumpDeps,
) {
  const { t, toast, currentRunId, isSessionWindow } = core

  // Opens the folded step group a jumped-to answer sits in (StreamLog).
  const quoteReveal = shallowRef<{ id: string; seq: number } | null>(null)
  let quoteRevealSeq = 0

  // What the quote links above the composer know of the side chats (draftQuoteLink).
  const quoteSideChats = computed<QuoteSideChats>(() => {
    if (isSessionWindow) return { status: 'popout' }
    const st = deps.state.value
    if (!st) return { status: 'unlisted' }
    return { status: 'listed', ids: new Set(st.tabs.flatMap((tab) => (tab.side ? [tab.side.id] : []))) }
  })

  const sourceGone = () => toast.error(t('streamLog.quotes.sourceGone'))

  /**
   * Show side chat `sideRunId`'s tab and flash what `q` quotes there. A tab not
   * found changes nothing (no new side chat is started); a message not in its
   * log says the source is gone. A session switched meanwhile stops it.
   */
  async function jumpToSideChatQuote(sideRunId: string, q: RunQuote) {
    const mainRunId = currentRunId.value
    const entryId = q.source_entry_id
    if (!mainRunId || !deps.panelHere || !entryId) return
    const st = await deps.loadedOrToast(mainRunId)
    if (!st || currentRunId.value !== mainRunId) return
    if (!revealSideChatTab(st, sideRunId)) return sourceGone()
    // The tab's watch in provideSideChat starts reading its log on this tick.
    await nextTick()
    await deps.historyRead().catch((e) => console.warn('side chat: reading the log for a quote jump failed', sideRunId, e))
    if (currentRunId.value !== mainRunId || deps.side.value?.id !== sideRunId) return
    quoteReveal.value = { id: entryId, seq: ++quoteRevealSeq }
    await nextTick()
    await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))
    if (currentRunId.value !== mainRunId) return
    const root = document.getElementById(SIDE_CHAT_TAB_PANEL_ID)
    const found = root && quoteSourceIn(root, { ...q, source_entry_id: entryId })
    // A tab still waiting, opening or failed, or an answer no longer in its log.
    if (!found) return sourceGone()
    flashQuoteSource(found.host, found.range)
  }

  return { quoteReveal, quoteSideChats, jumpToSideChatQuote }
}
