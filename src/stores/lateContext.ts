import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { foldCodexContext, type CodexContext } from '@/lib/codexContext'

/** App-wide copy of a Claude context record (`run:context`), sent besides `run:event:{id}`. */
export const RUN_CONTEXT_EVENT = 'run:context'

interface LateContextDeps {
  sessions: Map<string, { codexContext: CodexContext }>
  isListening: (runId: string) => boolean
}

/**
 * A warm park announces `run:done` right after `result`, which drops the run's
 * listeners, while Claude measures the window only after that `result`. The
 * record then reaches no per-run listener, so it is taken from the app-wide copy
 * here: only for a run that no longer listens (a listening run folds it in order
 * from its own buffer) and still has live state. Only the context meter changes.
 */
export function listenLateContext({ sessions, isListening }: LateContextDeps): Promise<UnlistenFn> {
  return listen<{ run_id?: unknown; event?: { engine?: unknown } }>(RUN_CONTEXT_EVENT, (e) => {
    const runId = e.payload?.run_id
    const record = e.payload?.event
    if (typeof runId !== 'string' || record?.engine !== 'claude' || isListening(runId)) return
    const s = sessions.get(runId)
    if (s) s.codexContext = foldCodexContext(s.codexContext, record)
  })
}
