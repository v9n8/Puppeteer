// Opens Settings › Features on the switches a "Turn on in Features" link names,
// from whichever window the caller lives in (FeatureOffHint, toasts, palette).
//
// - Inside SettingsView: its own `openPlace`, provided under SETTINGS_OPEN_PLACE.
//   In the Settings window that is the only way to change the section (it has
//   no route view), and in the main window it keeps the unsaved-changes check.
// - Another pop-out (Notes, PR inbox…): no route view either, so the
//   main window is asked to open the path (SCREEN_OPEN_ROUTE).
// - Main window or a session window: the router; settingsGuard opens Settings
//   where the user keeps it, or hands the link on from a session window.
import { inject, type InjectionKey } from 'vue'
import { useRouter } from 'vue-router'
import { emit } from '@tauri-apps/api/event'
import { SCREEN_OPEN_ROUTE, type ScreenOpenRoute } from '@/lib/detachedScreens'
import { featuresPlace, settingsHref, settingsLocation, type SettingsPlace } from '@/lib/settingsSections'
import { IS_POPOUT_WINDOW } from '@/lib/windowMode'
import { logNavError } from '@/lib/globalErrors'

/** Provided by SettingsView: shows a place in the Settings screen that renders the caller. */
export const SETTINGS_OPEN_PLACE: InjectionKey<(place: SettingsPlace) => Promise<void>> = Symbol('settingsOpenPlace')

/** Opens Settings › Features on `ids` from whichever window this runs in. Call in setup. */
export function useOpenFeatures(): (ids: string[]) => void {
  const openPlace = inject(SETTINGS_OPEN_PLACE, null)
  const router = useRouter()
  return (ids) => {
    const place = featuresPlace(ids)
    if (openPlace) {
      void openPlace(place)
      return
    }
    const loc = settingsLocation(place)
    if (IS_POPOUT_WINDOW) {
      emit<ScreenOpenRoute>(SCREEN_OPEN_ROUTE, { path: settingsHref(loc) })
        .catch((e) => console.error('[useOpenFeatures] cannot ask the main window to open Settings', e))
      return
    }
    router.push(loc).catch((err) => logNavError('openFeatures.open', err))
  }
}
