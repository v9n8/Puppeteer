// Closing a file tab drops the edits in its viewer, so ask first. Each FileViewer
// reports whether it is dirty (setTabDirty); every close path goes through
// confirmDiscard, which resolves true when nothing is at risk or the user discards.
import { reactive } from 'vue'
import { useI18n } from 'vue-i18n'
import { useConfirm } from '@/composables/useConfirm'
import { dirtyAmong, dirtyKey, dirtyOfRuns } from '@/lib/tabDiscard'
import { tabLabel, type SessionTabId } from '@/lib/sessionTabs'

const dirty = reactive(new Set<string>())

export function setTabDirty(runId: string, id: SessionTabId, value: boolean) {
  if (value) dirty.add(dirtyKey(runId, id))
  else dirty.delete(dirtyKey(runId, id))
}

/** A tab that went away without the user choosing (file deleted) leaves no flag behind. */
export function pruneTabDirty(runId: string, openIds: SessionTabId[]) {
  const live = new Set(openIds.map((id) => dirtyKey(runId, id)))
  for (const key of [...dirty]) if (key.startsWith(`${runId}|`) && !live.has(key)) dirty.delete(key)
}

export function useTabDiscard() {
  const { t } = useI18n()
  const { confirm } = useConfirm()

  async function confirmDiscard(runId: string, ids: SessionTabId[]): Promise<boolean> {
    return ask(dirtyAmong(runId, ids, dirty))
  }

  /** Closing a project tab: the unsaved file tabs of the Sessions `owns` picks. */
  async function confirmDiscardRuns(owns: (runId: string) => boolean): Promise<boolean> {
    return ask(dirtyOfRuns(dirty, owns))
  }

  async function ask(risky: SessionTabId[]): Promise<boolean> {
    if (!risky.length) return true
    const names = risky.map((id) => tabLabel(id.replace(/^file:/, '')).name).join(', ')
    return confirm({
      title: t('run.sessionTabs.discardTitle'),
      message: t('run.sessionTabs.discardMessage', { names }, risky.length),
      confirmLabel: t('run.sessionTabs.discard'),
    })
  }

  return { confirmDiscard, confirmDiscardRuns }
}
