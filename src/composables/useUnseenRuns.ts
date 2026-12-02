// The finished, unread runs (UX-106) as one computed set, for the History rows
// and the Dock badge: lib/unseenRuns' rule over the unread marks, the live
// sessions and the run records. A run of a project this window has not loaded
// has no record yet: what `list_unread_runs` said of it stands in (UX-107), so
// the project tabs, the Dock badge and the palette count every project.
import { computed, type ComputedRef } from 'vue'
import { unseenCountsByProject, unseenRunIds } from '@/lib/unseenRuns'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useRunsStore } from '@/stores/runs'
import { useUnreadRunsStore } from '@/stores/unreadRuns'

export function useUnseenRunIds(): ComputedRef<Set<string>> {
  const live = useLiveRunsStore()
  const runsStore = useRunsStore()
  const unread = useUnreadRunsStore()
  const meta = { get: (id: string) => runsStore.runMeta.get(id) ?? unread.info.get(id) }
  return computed(() => unseenRunIds(unread.unreadAt, live.sessions, meta))
}

/** Project id → its number of unseen runs (the project tabs, UX-107). */
export function useUnseenCounts(): ComputedRef<Map<string, number>> {
  const runsStore = useRunsStore()
  const unread = useUnreadRunsStore()
  const ids = useUnseenRunIds()
  return computed(() =>
    unseenCountsByProject(ids.value, (id) => runsStore.runMeta.get(id)?.project_id ?? unread.info.get(id)?.project_id),
  )
}
