// Archive / unarchive a session from a menu (History row, session header, Board
// card, the archived strip): one toast with Undo, the same refusal everywhere
// (CA-08). Also the `run:unarchived` listener: a message sent to an archived
// session (here or from the phone) brings it back, and the window says why.
import { ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { i18n } from '@/i18n'
import { useRunsStore, type RunRecord } from '@/stores/runs'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useToast } from '@/composables/useToast'
import { useUndoToast } from '@/composables/useUndoToast'
import { RUN_ARCHIVED_EVENT, RUN_UNARCHIVED_EVENT, isArchived, type ArchiveOutcome, type RunUnarchivedPayload } from '@/lib/runArchive'
import { IS_SESSION_WINDOW, SESSION_WINDOW_RUN_ID } from '@/lib/windowMode'

let listening: Promise<void> | null = null

/**
 * Follow `run:unarchived` in this window (once). The records update everywhere;
 * the toast shows in the main window and in the pop-out of that session.
 * Also `run:archived` (the auto-archive): the records update, quietly.
 */
export function listenRunUnarchived(): Promise<void> {
  listening ??= Promise.all([
    listen<RunUnarchivedPayload>(RUN_UNARCHIVED_EVENT, (e) => {
      const { run_id, run_ids } = e.payload ?? { run_id: '', run_ids: [] }
      useRunsStore().markArchived(run_ids, null)
      if (IS_SESSION_WINDOW && SESSION_WINDOW_RUN_ID !== run_id) return
      useToast().toast.info(i18n.global.t('run.archive.unarchivedByMessage'))
    }),
    listen<ArchiveOutcome>(RUN_ARCHIVED_EVENT, (e) => {
      const { run_ids, archived_at } = e.payload ?? { run_ids: [], archived_at: null }
      if (archived_at) useRunsStore().markArchived(run_ids, archived_at)
    }),
  ]).then(
    () => {},
    () => { /* no event bus (outside the Tauri shell): this window's own changes still apply */ },
  )
  return listening
}

export function useRunArchiveAction() {
  const runs = useRunsStore()
  const { toast } = useToast()
  const { toastError } = useFeatureErrorToast()
  const { undoable } = useUndoToast()
  const t = i18n.global.t
  /** The run whose archive change is in flight (its menu item is disabled). */
  const archivingRunId = ref<string | null>(null)

  async function setArchived(runId: string, archived: boolean, onChanged?: () => void) {
    await runs.setRunArchived(runId, archived)
    onChanged?.()
  }

  /**
   * Archive `run`, or bring it back. `running`: the session or a worker of it is
   * active (the caller knows best); refused here with the reason, as the backend would.
   */
  async function toggleArchive(run: RunRecord, opts: { running?: boolean; onChanged?: () => void } = {}) {
    const archive = !isArchived(run)
    if (archive && (opts.running ?? run.status === 'running')) {
      toast.error(t('run.archive.refusedRunning'))
      return
    }
    archivingRunId.value = run.id
    try {
      await setArchived(run.id, archive, opts.onChanged)
      if (!archive) {
        toast.success(t('run.archive.unarchived'))
        return
      }
      undoable(t('run.archive.archived'), () => setArchived(run.id, false, opts.onChanged))
    } catch (e) {
      toastError(e, { summary: t('errors.archiveFailed') })
    } finally {
      archivingRunId.value = null
    }
  }

  return { archivingRunId, toggleArchive }
}
