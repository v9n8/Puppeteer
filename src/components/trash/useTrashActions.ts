// Trash screen actions shared by TrashView and its tabs: one `busy` flag so every
// button waits for the running action, the purge loops, and the purge toasts.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { invoke } from '@/lib/tauri'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useToast } from '@/composables/useToast'
import type { TrashGroup } from '@/lib/trash'
import { TRASH_COMMANDS, type PurgeKindOutcome, type TrashKind } from '@/lib/trashKinds'
import { purgeNotices, type TrashPurgeReport, type TrashTab } from '@/lib/trashTabs'

export function useTrashActions(reload: () => Promise<void>) {
  const { t } = useI18n()
  const { toast } = useToast()
  const { toastError } = useFeatureErrorToast()
  /** An action is running: every button waits for it. */
  const busy = ref(false)

  /** Runs one action, then reloads; errors become a toast. */
  async function act(work: () => Promise<void>) {
    if (busy.value) return
    busy.value = true
    try {
      await work()
    } catch (e) {
      toastError(e, { summary: t('trash.toast.actionFailed') })
    } finally {
      busy.value = false
      void reload()
    }
  }

  /** Purges each run, collecting the transcripts the backend could not remove. */
  async function purgeRuns(runIds: string[]): Promise<string[]> {
    const leftover: string[] = []
    for (const runId of runIds) leftover.push(...(await invoke<string[]>('purge_run', { runId })))
    return leftover
  }

  /** Purges whole session blocks: a trashed project as a project, else its sessions. */
  async function purgeSessionGroups(groups: TrashGroup[]): Promise<string[]> {
    const leftover: string[] = []
    for (const group of groups) {
      if (group.projectTrashed) leftover.push(...(await invoke<string[]>('purge_project', { id: group.project.id })))
      else leftover.push(...(await purgeRuns(group.sessions.map((s) => s.run.id))))
    }
    return leftover
  }

  /** Purges every item of one kind: the files the backend could not remove and the items it could not purge. */
  async function purgeKind(kind: TrashKind): Promise<PurgeKindOutcome> {
    return invoke<PurgeKindOutcome>(TRASH_COMMANDS.purgeKind, { kind })
  }

  /** `generic`: the leftovers are any files, not only session transcripts. */
  function toastLeftovers(leftover: string[], generic: boolean) {
    const key = generic ? 'trash.item.purgedWithLeftovers' : 'trash.toast.purgedWithLeftovers'
    toast.error(t(key, { count: leftover.length, paths: leftover.join('\n') }, leftover.length))
  }

  function toastPurged(leftover: string[], done: string, generic = false) {
    if (leftover.length) toastLeftovers(leftover, generic)
    else toast.success(done)
  }

  /** Toasts a bulk purge: its errors, the files it left, the tabs it skipped; `done` only when all went. */
  function toastPurgeReport(report: TrashPurgeReport, done: string, skipped: TrashTab[] = []) {
    for (const notice of purgeNotices(report, skipped)) {
      if (notice.type === 'error') toast.error(notice.text)
      else if (notice.type === 'leftovers') toastLeftovers(notice.paths, !notice.transcriptsOnly)
      else if (notice.type === 'skipped') {
        const key = notice.afterErrors ? 'trash.toast.skipped' : 'trash.toast.emptySkipped'
        toast.error(t(key, { tabs: notice.tabs.map((tab) => t(`trash.tab.${tab}`)).join(', ') }))
      } else toast.success(done)
    }
  }

  return { busy, act, purgeRuns, purgeSessionGroups, purgeKind, toastPurged, toastPurgeReport }
}

export type TrashActions = ReturnType<typeof useTrashActions>
