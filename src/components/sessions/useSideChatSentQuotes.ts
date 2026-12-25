// The quote cards on the side chat's sent messages: the side run's rows, read
// while the panel shows it, as sets for the panel's log, and where a card's
// click leads (sideChatQuoteSets, the rule of the cards above its composer).
// A file card never gets here: the log opens it itself (open-file).
import { computed, shallowRef, watch } from 'vue'
import { quoteSourceLoadable } from '@/lib/liveQuoteJump'
import type { RunQuote } from '@/lib/quote'
import { latestQuoteRows, memoSideChatQuoteSets } from '@/lib/sideChatSentQuotes'
import { useRunsStore } from '@/stores/runs'
import { useQuoteSetRefresh } from './useQuoteSetRefresh'
import { useRunSession } from './useRunSession'
import { useSideChat } from './useSideChat'

export function useSideChatSentQuotes() {
  const session = useRunSession()
  const { state, side, entries, inWindow, jumpToSideChatQuote } = useSideChat()
  const runsStore = useRunsStore()
  // Read only while the panel shows; a tab, side chat or session switch changes the id.
  const runId = computed(() => (state.value?.visible ? side.value?.id ?? null : null))
  const rows = shallowRef<RunQuote[]>([])
  const load = latestQuoteRows((id) => runsStore.listRunQuotes(id), () => runId.value, (r) => { rows.value = r })
  // The same map while no card changes, so the log is not re-rendered by the main session streaming.
  const quoteSetsOf = memoSideChatQuoteSets()
  const view = computed(() => quoteSetsOf(rows.value, {
    sideRunId: side.value?.id ?? null,
    mainRunId: side.value?.main_run_id ?? null,
    inWindow,
    onScreen: session.shownHasMessage,
    moreLoadable: quoteSourceLoadable(session),
    sideHasMessage: (id) => entries.value.some((e) => e.kind === 'text' && e.mid === id),
  }))
  const quoteSets = computed(() => view.value.sets)
  watch(runId, (id) => {
    rows.value = []
    void load(id)
  }, { immediate: true })
  // A sent prompt's echo (or a queued one's record) names a set not read yet.
  useQuoteSetRefresh(entries, quoteSets, runId, load)

  function followSentQuote(q: RunQuote) {
    const link = view.value.links.get(q.id)
    if (link?.to === 'message') void session.jumpToQuote(link.quote)
    else if (link?.to === 'sideChat') void jumpToSideChatQuote(link.sideRunId, link.quote)
  }

  return { quoteSets, followSentQuote }
}
