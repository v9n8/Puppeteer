// Which file tabs hold unsaved edits that closing them would drop. The viewers
// report their dirty state (composables/useTabDiscard); these are the pure rules.
import type { SessionTabId, SessionTabsState } from './sessionTabs'

/** One entry of the dirty set: a tab id is only unique within its Session. */
export function dirtyKey(runId: string, id: SessionTabId): string {
  return `${runId}|${id}`
}

/** The tabs of `ids` with unsaved edits, in the same order. */
export function dirtyAmong(runId: string, ids: SessionTabId[], dirty: ReadonlySet<string>): SessionTabId[] {
  return ids.filter((id) => dirty.has(dirtyKey(runId, id)))
}

/**
 * The tabs with unsaved edits in every Session `owns` picks: closing a project
 * tab takes its Sessions' viewers with it. Split at the first `|`: a run id has
 * none, a file path may.
 */
export function dirtyOfRuns(dirty: Iterable<string>, owns: (runId: string) => boolean): SessionTabId[] {
  const out: SessionTabId[] = []
  for (const key of dirty) {
    const at = key.indexOf('|')
    if (at > 0 && owns(key.slice(0, at))) out.push(key.slice(at + 1) as SessionTabId)
  }
  return out
}

/** The tabs "Close other tabs" closes: all but `keepId` and the pinned ones. */
export function tabsClosedByOthers(state: SessionTabsState, keepId: SessionTabId): SessionTabId[] {
  return state.tabs.filter((t) => !t.pinned && t.id !== keepId).map((t) => t.id)
}
