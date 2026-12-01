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
  return dirtyKeysOfRuns(dirty, owns).map((key) => key.slice(key.indexOf('|') + 1) as SessionTabId)
}

/** The dirty-set keys behind `dirtyOfRuns`, to drop once the user discarded them. */
export function dirtyKeysOfRuns(dirty: Iterable<string>, owns: (runId: string) => boolean): string[] {
  return [...dirty].filter((key) => {
    const at = key.indexOf('|')
    return at > 0 && owns(key.slice(0, at))
  })
}

/**
 * The keys of `keys` not answered yet: one action that asks in two steps (a fetch,
 * then the linked issue number it needs) asks each unsaved tab once.
 */
export function keysToAsk(keys: string[], answered: ReadonlySet<string> | undefined): string[] {
  return answered ? keys.filter((key) => !answered.has(key)) : keys
}

/** The part of a route the leave rule reads (vue-router's route fits). */
export interface RouteLike {
  name?: unknown
  params: Record<string, unknown>
}

/**
 * The Sessions whose file viewers a navigation from `from` to `to` takes down.
 * The run screen remounts per Project and goes away for any other screen; on the
 * same Project it keeps its Session unless `to` names another one.
 */
export function runsLeftByRoute(from: RouteLike, to: RouteLike): (runId: string) => boolean {
  const onRunScreen = to.name === 'project-run' || to.name === 'project-run-detail'
  if (!onRunScreen || to.params.projectId !== from.params.projectId) return () => true
  const next = to.name === 'project-run-detail' ? to.params.runId : undefined
  return (runId) => next !== undefined && runId !== next
}

/** The tabs "Close other tabs" closes: all but `keepId` and the pinned ones. */
export function tabsClosedByOthers(state: SessionTabsState, keepId: SessionTabId): SessionTabId[] {
  return state.tabs.filter((t) => !t.pinned && t.id !== keepId).map((t) => t.id)
}
