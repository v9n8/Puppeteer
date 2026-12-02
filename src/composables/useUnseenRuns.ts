// The finished, unread runs (UX-106) as one computed set, for the History rows
// and the Dock badge: lib/unseenRuns' rule over the unread marks, the live
// sessions and the run records.
import { computed, type ComputedRef } from 'vue'
import { unseenRunIds } from '@/lib/unseenRuns'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useRunsStore } from '@/stores/runs'
import { useUnreadRunsStore } from '@/stores/unreadRuns'

export function useUnseenRunIds(): ComputedRef<Set<string>> {
  const live = useLiveRunsStore()
  const runsStore = useRunsStore()
  const unread = useUnreadRunsStore()
  return computed(() => unseenRunIds(unread.unreadAt, live.sessions, runsStore.runMeta))
}
