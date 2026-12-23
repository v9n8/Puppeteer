// Merge / diff of a conductor worker's branch from its result card (CA-47): the
// two backend commands, the confirm dialog before a merge, and the toast after.
// The backend refuses a merge while the worker runs, on a detached or
// mid-merge project, or with uncommitted tracked changes; its message is shown.
// The Compare screen merges its pick the same way, through `pick_compare_member`,
// which also archives the other members of the group.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { invoke } from '@/lib/tauri'
import { CMD_PICK_COMPARE } from '@/lib/compareGroup'
import { mergeConfirmMessage, mergeOutcomeMessage, type MergeOutcome, type WorkerDiff } from '@/lib/workerMerge'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'

/** The command that merges: a worker's branch, or a compare member's pick. */
export type MergeCommand = 'conductor_worker_merge' | typeof CMD_PICK_COMPARE

/** The confirm's own wording (a compare pick); the worker merge's when unset. */
export interface MergeConfirmText {
  title: string
  message: string
  confirmLabel: string
}

export function useWorkerMerge() {
  const { t } = useI18n()
  const { confirm } = useConfirm()
  const { toast } = useToast()
  const { toastError } = useFeatureErrorToast()
  /** The worker whose diff is loading or whose branch is merging; null when idle. */
  const busyId = ref<string | null>(null)

  function loadDiff(workerId: string): Promise<WorkerDiff> {
    return invoke<WorkerDiff>('conductor_worker_diff', { workerId })
  }

  /** Ask, then merge `diff`'s branch. True when it merged. */
  async function confirmAndMerge(
    workerId: string,
    diff: WorkerDiff,
    command: MergeCommand = 'conductor_worker_merge',
    confirmText?: MergeConfirmText,
  ): Promise<boolean> {
    if (diff.files.length === 0) {
      toast.info(t('conductor.merge.noChanges'))
      return false
    }
    if (!(await confirm({
      title: confirmText?.title ?? t('conductor.merge.confirmTitle'),
      message: confirmText?.message ?? mergeConfirmMessage(diff, t),
      confirmLabel: confirmText?.confirmLabel ?? t('conductor.merge.merge'),
      variant: 'primary',
    }))) return false
    busyId.value = workerId
    try {
      const outcome = command === CMD_PICK_COMPARE
        ? await invoke<MergeOutcome>(CMD_PICK_COMPARE, { runId: workerId })
        : await invoke<MergeOutcome>('conductor_worker_merge', { workerId })
      const msg = mergeOutcomeMessage(outcome, t)
      // A conflict lists files to fix by hand, so it stays up longer.
      if (msg.variant === 'success') toast.success(msg.text, 5000)
      else toast.error(msg.text, 10000)
      return outcome.status === 'merged'
    } catch (e) {
      toastError(e, { duration: 8000 })
      return false
    } finally {
      busyId.value = null
    }
  }

  /** The card's "Merge": read the diff for the confirm text, then ask and merge. */
  async function mergeWorker(workerId: string): Promise<void> {
    busyId.value = workerId
    let diff: WorkerDiff
    try {
      diff = await loadDiff(workerId)
    } catch (e) {
      toastError(e, { duration: 8000 })
      return
    } finally {
      busyId.value = null
    }
    await confirmAndMerge(workerId, diff)
  }

  return { busyId, loadDiff, confirmAndMerge, mergeWorker }
}
