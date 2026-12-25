// Quote cards on the side chat's sent messages: where each leads, by the rule
// of the cards above its composer (SE-51). The rows are read for the side run,
// so the backend finds each source in the side log, which starts with a copy
// of the main session: its offset is right only for the side chat's own
// answers. A main quote is looked up in the main log instead, and a quote no
// rule can follow has no link without being called gone. Kept free of Vue /
// `@/` imports so it can be unit-tested with `node --test`.

import { draftQuoteOf, quoteSetViews, type DraftQuoteLink, type QuoteCard, type QuoteSetView, type RunQuote } from './quote.ts'
import { sideChatDraftQuoteLink, type SideChatQuoteLinkContext } from './sideChatQuoteLink.ts'

export interface SideChatSentQuoteContext extends SideChatQuoteLinkContext {
  /** The session the side chat was forked from. */
  mainRunId: string | null
  /** The side log shows this answer now (not flushed to the log yet still counts). */
  sideHasMessage: (entryId: string) => boolean
}

export function sideChatSentQuoteLink(row: RunQuote, ctx: SideChatSentQuoteContext): DraftQuoteLink {
  const q = draftQuoteOf(row, row.id)
  if (q.kind === 'entry' || q.kind === 'prompt') {
    const own = !!ctx.sideRunId && q.run_id === ctx.sideRunId
    if (own && q.kind === 'entry' && row.source_offset === null && !ctx.sideHasMessage(q.source_entry_id)) {
      return { to: 'none', reason: 'gone' }
    }
    // Another side chat's message: no path puts one here; it leads nowhere.
    if (!own && q.run_id !== ctx.mainRunId) return { to: 'none', reason: 'gone' }
  }
  return sideChatDraftQuoteLink(q, ctx)
}

/** The side run's sets as the log's cards, and each card's link by row id. */
export function sideChatQuoteSets(
  rows: readonly RunQuote[],
  ctx: SideChatSentQuoteContext,
): { sets: Map<string, QuoteSetView>; links: Map<string, DraftQuoteLink> } {
  const links = new Map<string, DraftQuoteLink>()
  const sets = new Map<string, QuoteSetView>()
  for (const [set, view] of quoteSetViews(rows)) {
    const cards = view.cards.map(({ quote }): QuoteCard => {
      const link = sideChatSentQuoteLink(quote, ctx)
      links.set(quote.id, link)
      if (link.to !== 'none') return { quote, jumpable: true }
      return link.reason === null ? { quote, jumpable: false, linkless: true } : { quote, jumpable: false }
    })
    sets.set(set, { cards, prefix: view.prefix })
  }
  return { sets, links }
}

/** What each card shows (its link's kind and reason), as one comparable string. */
export function sideChatQuoteSignature(rows: readonly RunQuote[], ctx: SideChatSentQuoteContext): string {
  return rows.map((q) => {
    const link = sideChatSentQuoteLink(q, ctx)
    return `${q.id}:${link.to}:${link.to === 'none' ? link.reason : ''}`
  }).join('|')
}

/**
 * sideChatQuoteSets, handing back the last result while the rows and every
 * card's state are the same: the rule reads the main log, which changes on
 * each streamed delta, and a new map would re-render the whole side log.
 */
export function memoSideChatQuoteSets(): typeof sideChatQuoteSets {
  let last: { rows: readonly RunQuote[]; sig: string; result: ReturnType<typeof sideChatQuoteSets> } | null = null
  return (rows, ctx) => {
    const sig = sideChatQuoteSignature(rows, ctx)
    if (last && last.rows === rows && last.sig === sig) return last.result
    last = { rows, sig, result: sideChatQuoteSets(rows, ctx) }
    return last.result
  }
}

/**
 * Reads a run's rows and applies them only while that run is still shown and
 * no later read was asked for, so a switch never shows another run's cards. A
 * failed read leaves no rows: the bubbles keep their text.
 */
export function latestQuoteRows(
  list: (runId: string) => Promise<RunQuote[]>,
  shown: () => string | null,
  apply: (rows: RunQuote[]) => void,
  warn: (...args: unknown[]) => void = console.warn,
): (runId: string | null) => Promise<void> {
  let seq = 0
  return async (runId) => {
    if (!runId) return
    const mine = ++seq
    const current = () => mine === seq && shown() === runId
    try {
      const rows = await list(runId)
      if (current()) apply(rows)
    } catch (e) {
      warn('side chat: reading quotes failed', runId, e)
      if (current()) apply([])
    }
  }
}
