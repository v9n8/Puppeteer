// The calendar the user last created an event in (`calendar.last_calendar`, an app
// setting shared by every window): the event editor's and quick create's default.
// Only the editor writes it, after a create succeeded.
import { invoke } from '@/lib/tauri'
import { useAppSettingsStore } from '@/stores/appSettings'
import { LAST_CALENDAR_SETTING } from '@/lib/calendarQuickCreate'

export function useLastCalendar() {
  const appSettings = useAppSettingsStore()
  appSettings.ensureLoaded().catch((e) => console.warn('[calendar] settings load failed', e))

  /** `"<accountId>|<calendarId>"`, or '' when none is stored (or the settings are not loaded yet). */
  function lastCalendar(): string {
    return appSettings.settings?.[LAST_CALENDAR_SETTING] ?? ''
  }

  /** Store `key`, shown at once; the event is saved already, so a failed write only logs. */
  async function rememberCalendar(key: string): Promise<void> {
    if (lastCalendar() === key) return
    if (appSettings.settings) appSettings.settings[LAST_CALENDAR_SETTING] = key
    try {
      await invoke('update_setting', { key: LAST_CALENDAR_SETTING, value: key })
      void appSettings.notifyChanged([LAST_CALENDAR_SETTING])
    } catch (e) {
      console.warn('[calendar] could not remember the last calendar', e)
    }
  }

  return { lastCalendar, rememberCalendar }
}
