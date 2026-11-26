import { computed, watch } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { IS_MAC } from '@/lib/appMenu'
import { isRemoteMode } from '@/lib/ipc/remote'
import { unseenRunIds } from '@/lib/unseenRuns'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useRunsStore } from '@/stores/runs'

/** At most one warning a minute when the Dock refuses the count. */
const WARN_INTERVAL_MS = 60_000

/**
 * Main window only: the number on the macOS Dock icon is the count of finished
 * Sessions the user has not opened yet (CA-40); none clears it. A remote-desktop
 * window lists another machine's Sessions, so it leaves this Dock icon alone.
 */
export function useUnseenBadge(): void {
  // Only the macOS Dock shows this count; other platforms ignore the call (no
  // error), so skip it there.
  if (!IS_MAC || isRemoteMode()) return
  const live = useLiveRunsStore()
  const runsStore = useRunsStore()
  const count = computed(() => unseenRunIds(live.sessions.values(), runsStore.runMeta).size)
  // A failure can be transient (e.g. a window closing mid-call), so keep trying on
  // the next change; only the log is throttled.
  let lastWarnAt = 0
  watch(
    count,
    async (n) => {
      try {
        await getCurrentWindow().setBadgeCount(n || undefined)
      } catch (e) {
        const now = Date.now()
        if (now - lastWarnAt < WARN_INTERVAL_MS) return
        lastWarnAt = now
        console.warn('[unseen-badge] setBadgeCount failed', n, e)
      }
    },
    { immediate: true },
  )
}
