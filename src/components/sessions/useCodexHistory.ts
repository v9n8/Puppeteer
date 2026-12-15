// The Codex context-window state of the history pane, kept beside useRunLog so
// the log loader only needs a few call sites. Rules: lib/codexContext.

import { shallowRef } from 'vue'
import { createCodexContext, reloadCodexHistory, runContextSelection, type CodexContext } from '@/lib/codexContext'

type HasCodexContext = { codexContext: CodexContext }

export function useCodexHistory() {
  const state = shallowRef(createCodexContext())
  return {
    state,
    selection: runContextSelection,
    reset() {
      state.value = createCodexContext()
    },
    /** Takes a log window read from disk; true when it carries Codex context itself. */
    reload({ codexContext: page }: HasCodexContext, live?: HasCodexContext): boolean {
      state.value = reloadCodexHistory(page, state.value, live?.codexContext)
      return !!page.engine || page.awaitingScope
    },
  }
}
