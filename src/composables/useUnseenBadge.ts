import { computed, watch } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { isRemoteMode } from '@/lib/ipc/remote'
import { unseenRunIds } from '@/lib/unseenRuns'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useRunsStore } from '@/stores/runs'

/**
 * Main window only: the number on the macOS Dock icon is the count of finished
 * Sessions the user has not opened yet (CA-40); none clears it. A remote-desktop
 * window lists another machine's Sessions, so it leaves this Dock icon alone.
 */
export function useUnseenBadge(): void {
  if (isRemoteMode()) return
  const live = useLiveRunsStore()
  const runsStore = useRunsStore()
  const count = computed(() => unseenRunIds(live.sessions.values(), runsStore.runMeta).size)
  // Windows has no badge count: after the first refusal, stop asking.
  let unsupported = false
  watch(
    count,
    async (n) => {
      if (unsupported) return
      try {
        await getCurrentWindow().setBadgeCount(n || undefined)
      } catch (e) {
        unsupported = true
        console.warn('[unseen-badge] setBadgeCount failed; Dock badge off', e)
      }
    },
    { immediate: true },
  )
}
