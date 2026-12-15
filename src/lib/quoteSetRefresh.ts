// A user entry can name a quote set the loaded rows don't have: a steer's log
// record that reached this window from the backend (a late ACK, another
// window), where `noteSentQuotes` never ran. Free of Vue / `@/` imports so it
// can be unit-tested with `node --test`.

import type { StreamEntry } from './streamEvents'

/**
 * The quote sets `entries` name that `known` lacks and `asked` has not listed
 * yet; they are added to `asked`, so each is reported once.
 */
export function unseenQuoteSets(
  entries: readonly StreamEntry[],
  known: ReadonlyMap<string, unknown>,
  asked: Set<string>,
): string[] {
  const out: string[] = []
  for (const e of entries) {
    if (e.kind !== 'user' || !e.quoteSet || known.has(e.quoteSet) || asked.has(e.quoteSet)) continue
    asked.add(e.quoteSet)
    out.push(e.quoteSet)
  }
  return out
}
