// Where a quote card above the side chat's composer leads (SE-51). A quote of
// the side chat's own answer flashes in its log; one asked on the side from
// the main session leads to the main log, as in the main composer. The side
// chat's own window holds only the panel (RunView): no main log and no file
// tabs there, so those lead nowhere. Kept free of Vue / `@/` imports so it can
// be unit-tested with `node --test`.

import { draftQuoteLink, pendingRunQuotes, type DraftQuote, type DraftQuoteLink, type QuoteSideChats } from './quote.ts'

export interface SideChatQuoteLinkContext {
  /** The side chat the composer writes to; null while its fork is on the way. */
  sideRunId: string | null
  /** The composer is in the side chat's own window. */
  inWindow: boolean
  /** The main log shows this message now. */
  onScreen: (entryId: string) => boolean
  /** The main log may still load a message not on screen (quoteSourceLoadable). */
  moreLoadable: boolean
  /** The side chat tabs a quote brought back from another side chat can lead to (draftQuoteLink). */
  sideChatTabs?: QuoteSideChats
}

export function sideChatDraftQuoteLink(q: DraftQuote, ctx: SideChatQuoteLinkContext): DraftQuoteLink {
  if (q.kind === 'text') return { to: 'none', reason: null }
  if (q.kind !== 'file' && ctx.sideRunId && q.run_id === ctx.sideRunId) {
    // The jump finds an answer by its message id; a prompt record has none.
    return q.kind === 'entry'
      ? { to: 'sideChat', sideRunId: q.run_id, quote: pendingRunQuotes(q.run_id, '', [q])[0] }
      : { to: 'none', reason: null }
  }
  if (ctx.inWindow) return { to: 'none', reason: null }
  return draftQuoteLink(q, ctx.onScreen, ctx.moreLoadable, ctx.sideChatTabs)
}
