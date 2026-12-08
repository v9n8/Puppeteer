import { computed, watch } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { isRemoteMode } from '@/lib/ipc/remote'
import { desktopOs } from '@/lib/terminalApps'
import { badgeMode, overlayBadgeText } from '@/lib/unseenBadge'
import { renderOverlayBadgePng } from '@/lib/overlayBadgeIcon'
import { useUnseenRunIds } from '@/composables/useUnseenRuns'

/** At most one warning a minute when the OS refuses the badge. */
const WARN_INTERVAL_MS = 60_000

/**
 * Main window only: the app icon shows the count of finished Sessions the user has not
 * read yet (CA-40, UX-106) — a number on the macOS Dock and on the Linux launcher (where
 * it supports one), an overlay icon on the Windows taskbar button; none clears it. A
 * remote-desktop window lists another machine's Sessions, so it leaves this icon alone.
 */
export function useUnseenBadge(): void {
  if (isRemoteMode()) return
  const mode = badgeMode(desktopOs(navigator.userAgent))
  const unseen = useUnseenRunIds()
  const count = computed(() => unseen.value.size)
  // A failure can be transient (e.g. a window closing mid-call), so keep trying on
  // the next change; only the log is throttled.
  let lastWarnAt = 0
  // The overlay icon renders asynchronously: one that finishes after a newer count is dropped.
  let latest = 0
  watch(
    count,
    async (n) => {
      const call = ++latest
      try {
        if (mode === 'count') {
          await getCurrentWindow().setBadgeCount(n || undefined)
          return
        }
        const text = overlayBadgeText(n)
        const icon = text ? await renderOverlayBadgePng(text) : undefined
        if (call !== latest) return
        await getCurrentWindow().setOverlayIcon(icon)
      } catch (e) {
        const now = Date.now()
        if (now - lastWarnAt < WARN_INTERVAL_MS) return
        lastWarnAt = now
        console.warn(`[unseen-badge] ${mode === 'count' ? 'setBadgeCount' : 'setOverlayIcon'} failed`, n, e)
      }
    },
    { immediate: true },
  )
}
