/**
 * The Host's live selection (engine / model / mode / accounts) per run. A push
 * names its run: one that lands after the user moved to another run, project or
 * a new draft is kept for its own run and never shown on the one on screen.
 */
import type { RunMetaKind } from './protocol'

export interface RunMetaView {
  engine: string
  model: string
  permissionMode: string
  claudeAccountId: string
  codexAccountId: string
}

export function emptyRunMeta(): RunMetaView {
  return { engine: '', model: '', permissionMode: '', claudeAccountId: '', codexAccountId: '' }
}

/** `prev` with the fields this push reports. `null` is "no opinion" and keeps
 * the old value; `''` is a real value (e.g. the global account). */
export function mergeRunMeta(prev: RunMetaView | undefined, push: RunMetaKind): RunMetaView {
  const next = { ...(prev ?? emptyRunMeta()) }
  if (push.engine != null) next.engine = push.engine
  if (push.model != null) next.model = push.model
  if (push.permission_mode != null) next.permissionMode = push.permission_mode
  if (push.claude_account_id != null) next.claudeAccountId = push.claude_account_id
  if (push.codex_account_id != null) next.codexAccountId = push.codex_account_id
  return next
}

export function createRunMetas() {
  const byRun = new Map<string, RunMetaView>()
  return {
    /** Records a push; returns the run's merged selection. */
    put(push: RunMetaKind): RunMetaView {
      const next = mergeRunMeta(byRun.get(push.run_id), push)
      byRun.set(push.run_id, next)
      return next
    },
    /** A copy of the run's last known selection, or an empty one. */
    of(runId: string | null): RunMetaView {
      const known = runId ? byRun.get(runId) : undefined
      return known ? { ...known } : emptyRunMeta()
    },
    clear(): void {
      byRun.clear()
    },
  }
}
