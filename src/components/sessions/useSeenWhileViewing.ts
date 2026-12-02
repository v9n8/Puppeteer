// Reading a run (UX-106): the run open on this screen is read only while the
// user can see it, so a turn that ends behind another app or in a hidden window
// stays unread until the window comes back (`focus`, `visibilitychange`).
// A pop-out also tells the main window, whose store feeds the Dock badge. A
// remote-desktop window shows another machine's runs: this machine's badge is
// not theirs.
import { onUnmounted, ref, watch, type Ref } from 'vue'
import { emit } from '@tauri-apps/api/event'
import { isRemoteMode } from '@/lib/ipc/remote'
import { notifyRunSeen } from '@/lib/runSeen'
import { viewedRunId } from '@/lib/unseenRuns'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useUnreadRunsStore } from '@/stores/unreadRuns'

export function useSeenWhileViewing(runId: Ref<string | null>, isSessionWindow: boolean): void {
  const live = useLiveRunsStore()
  const unread = useUnreadRunsStore()
  // Bumped when the window gains or loses the user's eyes: `document.hidden`
  // and `hasFocus()` are not reactive.
  const shown = ref(0)
  const bump = () => { shown.value++ }
  window.addEventListener('focus', bump)
  window.addEventListener('blur', bump)
  document.addEventListener('visibilitychange', bump)
  onUnmounted(() => {
    window.removeEventListener('focus', bump)
    window.removeEventListener('blur', bump)
    document.removeEventListener('visibilitychange', bump)
  })

  watch(
    [runId, () => (runId.value ? unread.isUnread(runId.value) : false), shown],
    () => {
      const id = viewedRunId(runId.value, document)
      if (!id) return
      if (unread.isUnread(id)) live.markSeen(id)
      if (isSessionWindow && !isRemoteMode()) void notifyRunSeen(emit, id)
    },
    { immediate: true },
  )
}
