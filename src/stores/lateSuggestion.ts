import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { PROMPT_SUGGESTION_TYPE, applyPromptSuggestion } from '@/lib/promptSuggestion'
import type { StreamEntry } from '@/lib/streamEvents'

/** App-wide copy of a Claude `prompt_suggestion` (`run:suggestion`), sent besides `run:event:{id}`. */
export const RUN_SUGGESTION_EVENT = 'run:suggestion'

interface LateSuggestionDeps {
  sessions: Map<string, { entries: StreamEntry[] }>
  isListening: (runId: string) => boolean
}

/**
 * A warm park announces `run:done` right after `result`, which drops the run's
 * listeners, while Claude sends its suggested next prompt about a second after
 * that `result`. The record then reaches no per-run listener, so it is taken
 * from the app-wide copy here: only for a run that no longer listens (a
 * listening run applies it from its own stream, so it never lands twice) and
 * still has live state.
 */
export function listenLateSuggestion({ sessions, isListening }: LateSuggestionDeps): Promise<UnlistenFn> {
  return listen<{ run_id?: unknown; event?: Record<string, unknown> }>(RUN_SUGGESTION_EVENT, (e) => {
    const runId = e.payload?.run_id
    const event = e.payload?.event
    if (typeof runId !== 'string' || event?.type !== PROMPT_SUGGESTION_TYPE || isListening(runId)) return
    const s = sessions.get(runId)
    if (s) applyPromptSuggestion(s.entries, event)
  })
}
