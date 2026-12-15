// The Codex context-window state of the history pane. The session core owns it
// so the log loader writes it and the context meter reads it without either one
// handing it to the other. Rules: lib/codexContext.

import { shallowRef } from 'vue'
import { createCodexContext, reloadCodexHistory, runContextSelection, type CodexContext } from '@/lib/codexContext'
import { parseStreamLogWindow } from '@/lib/streamEvents'

type HasCodexContext = { codexContext: CodexContext }

export function useCodexHistory() {
  const state = shallowRef(createCodexContext())
  return {
    state,
    reset() {
      state.value = createCodexContext()
    },
    /** Parses a log window read from disk under its run's context selection. */
    parse(records: string[], seedModel: string | null, run?: Parameters<typeof runContextSelection>[0]) {
      return parseStreamLogWindow(records, { seedModel, contextSelection: runContextSelection(run) })
    },
    /** Takes a parsed log window; true when it carries Codex context itself. */
    reload({ codexContext: page }: HasCodexContext, live?: HasCodexContext): boolean {
      state.value = reloadCodexHistory(page, state.value, live?.codexContext)
      return !!page.engine || page.awaitingScope
    },
  }
}
