// A quote still in the composer has no log offset: when the user jumps to it,
// the log is asked where its message starts now. Free of Vue / `@/` imports so
// it can be unit-tested with `node --test`.

import type { RunQuote } from './quote'

export type QuoteSourceFound = { status: 'found'; offset: number } | { status: 'gone' } | { status: 'stale' }

/**
 * Ask the log where a draft quote's message starts. Only a quote of the
 * session shown can be located (an offset is valid only in its own log).
 * `stillHere` false after the lookup (session switched, history view left) =
 * stale: the caller stops without a word. A failure is logged, then reads as gone.
 */
export async function locateQuoteSource(
  q: RunQuote,
  runId: string,
  locate: (runId: string, messageId: string) => Promise<number | null>,
  stillHere: () => boolean,
): Promise<QuoteSourceFound> {
  const id = q.source_entry_id
  if (!id || q.run_id !== runId) return { status: 'gone' }
  let offset: number | null
  try {
    offset = await locate(runId, id)
  } catch (e) {
    console.warn('quote jump: locating the quoted message failed', runId, id, e)
    return stillHere() ? { status: 'gone' } : { status: 'stale' }
  }
  if (!stillHere()) return { status: 'stale' }
  return offset === null ? { status: 'gone' } : { status: 'found', offset }
}
