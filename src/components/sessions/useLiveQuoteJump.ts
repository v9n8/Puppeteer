// Wraps useRunLog's quote jump for the live pane: a quote whose message is not
// in the live copy pages the copy back to it first (useLivePaging
// `showLiveFrom`), staying live, then lands like any jump. The decisions live
// in lib/liveQuoteJump; this only wires the session's state into them.

import { liveQuoteJumper } from '@/lib/liveQuoteJump'
import type { RunSessionCore } from './useRunSessionCore'
import type { RunLog } from './useRunLog'

export function useLiveQuoteJump(core: Pick<RunSessionCore, 't' | 'toast' | 'currentRunId' | 'runsStore'>, log: RunLog) {
  const jumpToQuote = liveQuoteJumper({
    currentRunId: core.currentRunId,
    pane: log,
    shownHasMessage: log.shownHasMessage,
    locate: (r, m) => core.runsStore.locateRunMessage(r, m),
    showLiveFrom: log.showLiveFrom,
    jumpToQuote: log.jumpToQuote,
    sourceGone: () => core.toast.error(core.t('streamLog.quotes.sourceGone')),
  })
  return { jumpToQuote }
}
