// History's "Unread" filter (UX-107): the list keeps only the sessions with the
// unread dot (and the one open now), and "Mark all as read" clears every unread
// session of the project. Part of useRunHistoryList: it gets the runs that passed
// the search, the archive view and the flag filter, and hands back those it keeps.
import { computed, reactive, type ComputedRef, type Ref } from 'vue'
import type { RunRecord } from '@/stores/runs'
import { useUnreadRunsStore } from '@/stores/unreadRuns'
import { useUnseenRunIds } from '@/composables/useUnseenRuns'
import { useToast } from '@/composables/useToast'
import { filterUnseen } from '@/lib/unseenRuns'

/** The choice of each project, kept while the app is open, like the flag filter. */
const onByProject = reactive(new Map<string, boolean>())

export function useRunUnreadFilter(
  projectId: ComputedRef<string>,
  runs: ComputedRef<RunRecord[]>,
  currentRunId: Ref<string | null>,
) {
  const unreadRuns = useUnreadRunsStore()
  const unseenIds = useUnseenRunIds()
  const { toast } = useToast()

  const unreadOnly = computed<boolean>({
    get: () => onByProject.get(projectId.value) ?? false,
    set: (value) => { onByProject.set(projectId.value, value) },
  })
  const unreadTotal = computed(() => runs.value.filter((r) => unseenIds.value.has(r.id)).length)
  const unreadFilteredRuns = computed(() =>
    unreadOnly.value ? filterUnseen(runs.value, unseenIds.value, currentRunId.value) : runs.value,
  )

  async function markAllRead() {
    try {
      await unreadRuns.markProjectRead(projectId.value)
    } catch (e) {
      toast.error(String(e))
    }
  }

  return { unreadOnly, unreadTotal, unreadFilteredRuns, markAllRead }
}
