// The whole-session prompt list behind the prompt navigator and minimap
// (components/sessions/useRunLog.ts `loadSessionTurns`), kept apart from the
// composable so `node --test` can run it. Pure: no Vue / store imports.
import { applyStreamEvent, createStreamState, type StreamEntry } from './streamEvents'

/** One prompt of the session: its label, the byte offset of its log record, and its send time when known. */
export type SessionTurn = { label: string; offset: number; at?: number }

/**
 * Prompts of a session from its pruned user records (`offset` + raw `json`),
 * fed through the SAME parser the log view uses, one at a time, so compaction
 * summaries / slash-command messages are filtered identically. A real prompt
 * is always the last entry its record pushes, so the tail is identity-compared.
 * Unparseable records are skipped.
 */
export function scanSessionTurns(
  records: readonly { offset: number; json: string }[],
  label: (text: string) => string,
): SessionTurn[] {
  const state = createStreamState()
  const turns: SessionTurn[] = []
  let lastUser: StreamEntry | null = null
  for (const r of records) {
    try {
      applyStreamEvent(state, JSON.parse(r.json))
    } catch {
      continue
    }
    const last = state.entries[state.entries.length - 1]
    if (last && last.kind === 'user' && last !== lastUser) {
      lastUser = last
      turns.push({ label: label(last.text), offset: r.offset, ...(last.at === undefined ? {} : { at: last.at }) })
    }
  }
  return turns
}
