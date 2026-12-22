import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// Stats is a detachable screen: the route guard sends every entry (sidebar,
// palette, in-app links, a link emitted from another window) to its own window
// when that is where the user keeps it.
const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const template = (src) => src.slice(src.indexOf('<template>'))

test('UX-98: the /stats route goes through the screen guard', () => {
  const src = read('router/index.ts')
  assert.match(src, /import \{ STATS_PATH, openStatsWindow, statsTarget \} from '\.\.\/lib\/statsWindow'/)
  // The asked tab (`?tab=`) reaches the Stats window too.
  assert.match(src, /const tab = statsTabFromQuery\(to\.query\.tab\)\s*const project = statsProjectFromQuery\(to\.query\.project\)\s*return screenGuard\(\{ \.\.\.statsTarget, openWindow: \(\) => openStatsWindow\(tab, project\) \}\)\(to, from\)/)
  assert.match(read('lib/navigation.ts'), /\{ path: '\/stats',[^\n]*feature: 'usage\.stats', screen: 'stats' \}/)
})

test('UX-98: the Stats window is one gated window with a remembered place', () => {
  const src = read('lib/statsWindow.ts')
  assert.match(src, /const STATS_WINDOW_LABEL = 'stats'/)
  assert.match(src, /isOnAfterLoad\('usage\.stats'\)/)
  assert.match(src, /WebviewWindow\.getByLabel\(popoutLabel\(STATS_WINDOW_LABEL\)\)/)
  assert.match(src, /new URLSearchParams\(\{\s*statsWindow: '1',\s*\.\.\.\(tab \? statsTabQuery\(tab\) : \{\}\),\s*\.\.\.\(tab && project \? \{ project \} : \{\}\),\s*\}\)/)
  assert.match(src, /url: popoutUrl\(`index\.html\?\$\{query\.toString\(\)\}`\)/)
  // An open window is told the tab (and the Sessions project); a new one reads them from its URL.
  assert.match(src, /if \(tab\) await emit<StatsOpen>\(STATS_WINDOW_OPEN_TAB, \{ tab, project \}\)/)
  assert.match(read('views/StatsView.vue'), /const open = statsOpenFromPayload\(e\.payload\)/)
  assert.match(src, /placementOptions\('stats',/)
  assert.match(src, /trackWindowForTray\(win\)/)
  assert.match(src, /trackWindowBounds\(win, 'stats'\)/)
})

test('UX-98: the pop-out host renders the Stats window with its dialog and toast hosts', () => {
  assert.match(read('lib/windowMode.ts'), /export const IS_STATS_WINDOW = params\.get\('statsWindow'\) === '1'/)
  assert.match(read('lib/windowMode.ts'), /\|\|\s*IS_STATS_WINDOW\b/)
  const host = read('components/app/AppPopoutHost.vue')
  assert.match(host, /IS_STATS_WINDOW as isStatsWindow/)
  assert.match(template(host), /<StatsWindow v-else-if="isStatsWindow" \/>/)
  const win = template(read('views/StatsWindow.vue'))
  assert.match(win, /<StatsView windowed /)
  assert.match(win, /<ConfirmModal \/>/)
  assert.match(win, /<ToastHost \/>/)
})

test('UX-98: Stats has "Open in new window" in the main window and "Move back" in its own', () => {
  const tpl = template(read('views/StatsView.vue'))
  assert.match(tpl, /<MergeBackButton v-if="windowed" screen="stats" :path="mergePath" \/>/)
  assert.match(tpl, /<DetachButton v-else :target="detachTarget" \/>/)
  // Both moves keep the tab shown.
  const src = read('views/StatsView.vue')
  assert.match(src, /const detachTarget = computed\(\(\) => \(\{ \.\.\.statsTarget, openWindow: \(\) => openStatsWindow\(tab\.value\) \}\)\)/)
  assert.match(src, /const mergePath = computed\(\(\) => statsTabPath\(STATS_PATH, tab\.value\)\)/)
})

test('UX-98: the stats and remote-stats windows get the app permissions', () => {
  const { windows } = JSON.parse(read('../src-tauri/capabilities/default.json'))
  assert.ok(windows.includes('stats'))
  assert.ok(windows.includes('remote-stats'))
})

test('UX-98: the menu-bar switcher names the Stats window', () => {
  assert.match(read('lib/windowNames.ts'), /if \(windowLabel === 'stats'\) return t\('stats\.title'\)/)
})
