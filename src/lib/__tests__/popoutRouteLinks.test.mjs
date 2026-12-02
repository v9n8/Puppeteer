import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// A pop-out window with no router view cannot follow a RouterLink: the link must
// ask the main window to open the page (SCREEN_OPEN_ROUTE) there, and stay a
// RouterLink when the screen sits in the main window.
const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const template = (src) => src.slice(src.indexOf('<template>'))

test('FX-10: the Storage settings Stats link opens Stats in the main window from the Settings window', () => {
  const src = read('components/settings/StorageSettings.vue')
  assert.match(src, /import \{ IS_SETTINGS_WINDOW \} from '@\/lib\/windowMode'/)
  // On the Storage tab, what the card is about.
  assert.match(src, /const STATS_STORAGE = '\/stats\?tab=storage'/)
  assert.match(src, /emitEvent\(SCREEN_OPEN_ROUTE, \{ path: STATS_STORAGE \} satisfies ScreenOpenRoute\)/)
  const tpl = template(src)
  assert.match(tpl, /<button v-if="IS_SETTINGS_WINDOW" type="button"[^>]*@click="openStats"/)
  assert.match(tpl, /<RouterLink v-else :to="STATS_STORAGE"/)
})

test('FX-10: the Gantt no-board banner link opens Projects › Board in the main window from the Gantt window', () => {
  const src = read('views/IssuesGanttView.vue')
  assert.match(src, /new URLSearchParams\(projectPageQuery\(selectedProjectId\.value, 'board'\)\)/)
  assert.match(src, /emitEvent\(SCREEN_OPEN_ROUTE, \{ path \} satisfies ScreenOpenRoute\)/)
  const tpl = template(src)
  assert.match(tpl, /<button v-if="isGanttWindow" type="button"[^>]*@click="openBoardProject"/)
  assert.match(tpl, /<RouterLink v-else :to="\{ path: '\/projects', query: projectPageQuery\(selectedProjectId, 'board'\) \}"/)
})
