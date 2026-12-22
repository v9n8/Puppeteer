import { invoke } from '@tauri-apps/api/core'
import { useRunsStore } from '@/stores/runs'
import { useUnreadRunsStore } from '@/stores/unreadRuns'
import { restoreRuns, type RestoreItem, type RestoreResult } from '@/lib/runRestore'

/**
 * Undo of "move to Trash": `restore_run` (as in the Trash view), then re-read the runs and the
 * unread marks so History and Board show them again. Tabs and windows closed when a run was
 * deleted stay closed.
 */
export function useRunRestore() {
  const runs = useRunsStore()
  const unreadRuns = useUnreadRunsStore()

  function restoreTrashedRuns(items: RestoreItem[]): Promise<RestoreResult> {
    return restoreRuns(items, {
      restore: (runId) => invoke<void>('restore_run', { runId }),
      loadedProjectId: () => runs.loadedProjectId,
      refetchRuns: (projectId) => runs.fetchRuns(projectId),
      reloadUnread: () => unreadRuns.loadAll(),
    })
  }

  /** One run; a failure rejects, so the Undo toast shows it. */
  async function restoreTrashedRun(runId: string, projectId: string): Promise<void> {
    const { failed, firstError } = await restoreTrashedRuns([{ id: runId, projectId }])
    if (failed) throw firstError
  }

  return { restoreTrashedRun, restoreTrashedRuns }
}
