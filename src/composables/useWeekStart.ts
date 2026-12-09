// The week start every calendar reads, so a setting only has to change this file.
import { computed, type ComputedRef } from 'vue'
import { parseWeekStart, type WeekStart } from '@/lib/weekStart'
import { useAppSettingsStore } from '@/stores/appSettings'

/** Monday until the settings load; follows a save in any window (stores/appSettings.ts re-reads). */
export function useWeekStart(): ComputedRef<WeekStart> {
  const appSettings = useAppSettingsStore()
  appSettings.ensureLoaded().catch((e) => console.warn('[weekStart] settings load failed', e))
  return computed(() => parseWeekStart(appSettings.settings?.week_start))
}
