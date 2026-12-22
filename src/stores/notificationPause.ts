// This window's copy of the "Pause notifications" deadline, for the tray menu and
// Settings › Notifications. The backend keeps the real one and drops banners
// itself; `settings:changed` (sent by the backend on every change, tray clicks
// included) keeps every window's copy in step, and `createPauseTracker` keeps it
// on the wall clock (sleep, clock changes).
import { defineStore } from 'pinia'
import { ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { SETTINGS_CHANGED, type SettingsChanged } from '@/lib/settingsSync'
import { createPauseTracker, PAUSED_UNTIL_KEY, type PausePreset } from '@/lib/notificationPause'

export const useNotificationPauseStore = defineStore('notificationPause', () => {
  /** The active deadline (Unix ms), 0 when not paused. */
  const until = ref(0)
  let started = false
  const tracker = createPauseTracker(
    (value) => {
      until.value = value
    },
    () => void load(),
  )

  async function load() {
    try {
      tracker.set(await invoke<number>('get_notifications_paused_until'))
    } catch (e) {
      console.warn('[notificationPause] get_notifications_paused_until failed', e)
    }
  }

  /** Once per window. */
  function start() {
    if (started) return
    started = true
    void load()
    listen<SettingsChanged>(SETTINGS_CHANGED, (e) => {
      if (e.payload?.keys?.includes(PAUSED_UNTIL_KEY)) void load()
    }).catch((e) => console.debug('[notificationPause] no event bridge', e))
    // Back from sleep or from another app: check at once instead of at the next tick.
    if (typeof window !== 'undefined') window.addEventListener('focus', tracker.check)
    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', () => {
        if (!document.hidden) tracker.check()
      })
    }
  }

  /** Pause by preset, or resume (`off`). Throws the backend's error. */
  async function pause(preset: PausePreset) {
    tracker.set(await invoke<number>('set_notifications_pause', { preset }))
  }

  return { until, start, pause }
})
