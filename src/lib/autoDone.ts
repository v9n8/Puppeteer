// PR Inbox "Auto-set Done when the PR is merged" (src-tauri/src/pr_inbox/auto_done):
// after a background check the backend tags the runs whose GitHub PR ended and
// broadcasts what it changed; the main window shows one toast with Undo. Pure
// (deps injected), unit-tested with `node --test src/lib/__tests__/autoDone.test.mjs`.

/** Setting key (`AUTO_DONE_KEY`): 'true' = on; anything else is off (the default). */
export const AUTO_DONE_SETTING = 'pr_inbox.auto_done'
/** Backend event (`AUTO_DONE_EVENT`) after a round that tagged at least one run. */
export const AUTO_DONE_EVENT = 'pr-inbox://auto-done'

/** One tagged run and its flag before (null = No flag). */
export interface AutoDoneRun {
  runId: string
  projectId: string
  previousFlagId: string | null
}

export interface AutoDoneApplied {
  doneFlagId: string
  runs: AutoDoneRun[]
}

export function parseAutoDone(raw: unknown): boolean {
  return raw === 'true'
}

const isText = (v: unknown): v is string => typeof v === 'string' && v !== ''

function parseRun(raw: unknown): AutoDoneRun | null {
  if (!raw || typeof raw !== 'object') return null
  const { run_id, project_id, previous_flag_id } = raw as Record<string, unknown>
  if (!isText(run_id) || !isText(project_id)) return null
  if (previous_flag_id !== null && !isText(previous_flag_id)) return null
  return { runId: run_id, projectId: project_id, previousFlagId: previous_flag_id }
}

/** The event payload, its malformed rows dropped; null when it is not one. */
export function parseApplied(payload: unknown): AutoDoneApplied | null {
  if (!payload || typeof payload !== 'object') return null
  const { done_flag_id, runs } = payload as Record<string, unknown>
  if (!isText(done_flag_id) || !Array.isArray(runs)) return null
  return { doneFlagId: done_flag_id, runs: runs.map(parseRun).filter((r): r is AutoDoneRun => r !== null) }
}

/** Put each run's previous flag back, one by one; a failure does not stop the others. */
export async function undoAutoDone(
  runs: readonly AutoDoneRun[],
  setFlag: (runId: string, flagId: string | null) => Promise<unknown>,
): Promise<{ done: string[]; failed: string[] }> {
  const done: string[] = []
  const failed: string[] = []
  for (const run of runs) {
    try {
      await setFlag(run.runId, run.previousFlagId)
      done.push(run.runId)
    } catch (e) {
      console.warn('[autoDone] undo failed', run.runId, e)
      failed.push(run.runId)
    }
  }
  return { done, failed }
}

/** The toast text; the count also picks the plural form (`a | b` messages). */
export function appliedMessage(n: number, t: (key: string, params: { n: number }, plural: number) => string): string {
  return t('prInbox.autoDone.applied', { n }, n)
}
