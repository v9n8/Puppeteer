// A new launch of the app vs. a reload of the window. A webview keeps its
// sessionStorage across a reload and starts with an empty one when the app
// starts again, so a flag set there on the first load tells the two apart.
// Tested in __tests__/appLaunch.test.mjs.

const LAUNCH_KEY = 'puppeteer.appLaunched'

/**
 * True on the first load of this window since the app started, false on a
 * reload. Each window has its own sessionStorage, so ask only from the main
 * window (a pop-out opened later would see an empty one too). When
 * sessionStorage can't be used, false: nothing launch-only runs.
 */
export function isNewAppLaunch(session: Pick<Storage, 'getItem' | 'setItem'> = sessionStorage): boolean {
  try {
    if (session.getItem(LAUNCH_KEY)) return false
    session.setItem(LAUNCH_KEY, '1')
    return true
  } catch (e) {
    console.warn('[appLaunch] sessionStorage unavailable, treated as a reload', e)
    return false
  }
}
