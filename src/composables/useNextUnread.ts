// Find and open the next unread session (UX-107). Shared by the command palette
// ("Next unread session") and the composer's Cmd/Ctrl+Enter send.
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { focusSessionWindow } from '@/lib/sessionWindow'
import { nextUnseenRunId } from '@/lib/unseenRuns'
import { logNavError } from '@/lib/globalErrors'
import { useRunsStore } from '@/stores/runs'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useUnreadRunsStore } from '@/stores/unreadRuns'
import { useUnseenRunIds } from '@/composables/useUnseenRuns'

export interface UnreadTarget {
  id: string
  projectId: string
  title: string
}

export function useNextUnread() {
  const { t } = useI18n()
  const router = useRouter()
  const runs = useRunsStore()
  const live = useLiveRunsStore()
  const unread = useUnreadRunsStore()
  const unseenIds = useUnseenRunIds()

  /** False when a route guard kept the current page (nothing was opened). */
  async function openSession(runId: string, projectId: string): Promise<boolean> {
    if (await focusSessionWindow(runId)) {
      live.markSeen(runId)
      return true
    }
    const failure = await router.push({ name: 'project-run-detail', params: { projectId, runId } }).catch((err) => {
      logNavError('nextUnread.open', err)
      return true
    })
    return !failure
  }

  /** The run open in this window now, if any: "next" passes over it. */
  function openRunId(): string | null {
    const id = router.currentRoute.value.params.runId
    return typeof id === 'string' ? id : null
  }

  // The session unread the longest, in any project; opening it reads it, so the
  // next call goes on to the one after.
  function nextUnread(): UnreadTarget | null {
    const id = nextUnseenRunId(unseenIds.value, unread.unreadAt, openRunId())
    const projectId = id ? runs.runMeta.get(id)?.project_id ?? unread.info.get(id)?.project_id : undefined
    if (!id || !projectId) return null
    const title = runs.runMeta.get(id)?.title?.trim() || t('palette.untitledSession')
    return { id, projectId, title }
  }

  return { openSession, nextUnread }
}
