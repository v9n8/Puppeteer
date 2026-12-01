// Closing a file tab drops the edits in its viewer, so ask first. Each FileViewer
// reports whether it is dirty (setTabDirty); every close path goes through
// confirmDiscard, which resolves true when nothing is at risk or the user discards.
import { reactive } from 'vue'
import { useI18n } from 'vue-i18n'
import { useConfirm } from '@/composables/useConfirm'
import { dirtyAmong, dirtyKey, dirtyKeysOfRuns, dirtyOfRuns, keysToAsk } from '@/lib/tabDiscard'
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

  /**
   * Closing a project tab: the unsaved file tabs of the Sessions `owns` picks.
   * The tab goes for sure once discarded, so its flags go now: the switch to the
   * next tab would otherwise ask again before the viewers unmount.
   */
  async function confirmDiscardRuns(owns: (runId: string) => boolean): Promise<boolean> {
    const keys = dirtyKeysOfRuns(dirty, owns)
    if (!(await ask(dirtyOfRuns(keys, owns)))) return false
    for (const key of keys) dirty.delete(key)
    return true
  }

  /**
   * Leaving the Session on screen (another Session or screen): its unsaved file
   * tabs, for the Sessions `leaving` picks. Asks only: the switch may still not
   * happen (a failed fetch, a declined fork), and then the edits stay flagged.
   * `answered` holds the tabs an earlier step of the same action already asked about.
   */
  async function confirmLeave(leaving: (runId: string) => boolean, answered?: Set<string>): Promise<boolean> {
    const keys = keysToAsk(dirtyKeysOfRuns(dirty, leaving), answered)
    if (!(await ask(dirtyOfRuns(keys, leaving), true))) return false
    for (const key of keys) answered?.add(key)
    return true
  }

  /**
   * Leaving before the path changes anything (creates a Session, pins a project
   * tab), so Cancel leaves nothing behind. On Discard: a callback that drops the
   * discarded flags, to call right before the push, or the router guard would
   * ask again. Null on Cancel.
   */
  async function confirmLeaveFirst(leaving: (runId: string) => boolean): Promise<(() => void) | null> {
    const keys = dirtyKeysOfRuns(dirty, leaving)
    if (!(await ask(dirtyOfRuns(keys, leaving), true))) return null
    return () => {
      for (const key of keys) dirty.delete(key)
    }
  }

  /** `leaving`: the user is switching away, not closing tabs, and the text says so. */
  async function ask(risky: SessionTabId[], leaving = false): Promise<boolean> {
    if (!risky.length) return true
    const names = risky.map((id) => tabLabel(id.replace(/^file:/, '')).name).join(', ')
    return confirm({
      title: t('run.sessionTabs.discardTitle'),
      message: leaving
        ? t('run.sessionTabs.leaveMessage', { names })
        : t('run.sessionTabs.discardMessage', { names }, risky.length),
      confirmLabel: t(leaving ? 'run.sessionTabs.leave' : 'run.sessionTabs.discard'),
    })
  }

  return { confirmDiscard, confirmDiscardRuns, confirmLeave, confirmLeaveFirst }
}
