// The SDK's suggested next prompt (UX-104). Claude sends one `prompt_suggestion`
// after a turn's `result`; it rides on that result entry instead of being an
// entry of its own, so turn stats, turn navigation, Copy and ⌘F read the log
// exactly as before. It is in the run's log, so a reloaded session offers it
// again while nothing came after it. Kept free of Vue / DOM / `@/` imports so
// it can be unit-tested with `node --test`.
import type { StreamEntry } from './streamEvents'

export const PROMPT_SUGGESTION_TYPE = 'prompt_suggestion'

/** Put a `prompt_suggestion` on the latest result (a new object: StreamLog's v-memo keys on identity). */
export function applyPromptSuggestion(entries: StreamEntry[], e: Record<string, unknown>): void {
  const text = typeof e.suggestion === 'string' ? e.suggestion.trim() : ''
  if (!text) return
  for (let i = entries.length - 1; i >= 0; i--) {
    const entry = entries[i]
    if (entry.kind === 'user') return
    if (entry.kind === 'result') {
      entries[i] = { ...entry, suggestion: text }
      return
    }
  }
}

/**
 * The suggestion to offer under the last turn, or null. Only while that turn
 * ended well and nothing but log lines came after it: a new message, a cut
 * mark or a turn the engine started itself all take it away.
 */
export function shownSuggestion(entries: readonly StreamEntry[]): string | null {
  for (let i = entries.length - 1; i >= 0; i--) {
    const entry = entries[i]
    if (entry.kind === 'log') continue
    if (entry.kind !== 'result' || entry.is_error) return null
    return entry.suggestion ?? null
  }
  return null
}
