// UX-170: History and Archive are two tabs beside each other at the top of the
// History column, with the flag filter at the right end, shared by both
// (source-level, like reviewUiV3.test.mjs). The tab rules are lib/runArchive,
// tested in runArchive.test.mjs.
// Run: node --test src/lib/__tests__/historyViewTabs.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'

const SRC = new URL('../../', import.meta.url).pathname
const read = (p) => readFileSync(SRC + p, 'utf8')
const json = (p) => JSON.parse(read(p))

test('the header holds the tabs on the left and the flag filter alone at the right end', () => {
  const rail = read('components/sessions/RunSessionRail.vue')
  const header = rail.slice(rail.indexOf('<HistoryViewTabs />') - 200, rail.indexOf('<MultiSelectBar'))
  assert.match(header, /<HistoryViewTabs \/>\s*<div class="ml-auto flex min-w-0 justify-end">\s*<HistoryFlagFilter \/>\s*<\/div>/)
  assert.doesNotMatch(header, /justify-between/)
  assert.doesNotMatch(rail, /HistoryArchiveFilter|run\.archive\.empty/)
  assert.equal(existsSync(SRC + 'components/sessions/HistoryArchiveFilter.vue'), false)
})

test('a tab shows only while its side has sessions, and counts what it lists', () => {
  const tabs = read('components/sessions/HistoryViewTabs.vue')
  assert.match(tabs, /\.filter\(\(tab\) => archiveSides\.value\[tab\.view\] > 0\)/)
  assert.match(tabs, /role="tablist"/)
  assert.match(tabs, /role="tab"/)
  assert.match(tabs, /:aria-selected="archiveView === tab\.view"/)
  assert.match(tabs, /@click="archiveView = tab\.view"/)
  assert.match(tabs, /\{\{ archiveTabCounts\[tab\.view\] \}\}/)
})

test('the flag filter runs before the tab, so both tabs count under it; the tab falls back when emptied', () => {
  const list = read('components/sessions/useRunHistoryList.ts')
  assert.match(list, /useRunFlagFilter\(projectId, searchedRuns\)/)
  assert.match(list, /useRunArchiveFilter\(projectId, flagFilteredRuns, projectRuns\)/)
  const filter = read('components/sessions/useRunArchiveFilter.ts')
  // TU-11: the snooze rule rides along, so the Snoozed tab counts under the same filters.
  assert.match(filter, /archiveSides = computed\(\(\) => archiveSideCounts\(projectRuns\.value, isSnoozed\)\)/)
  assert.match(filter, /archiveTabCounts = computed\(\(\) => archiveSideCounts\(filteredRuns\.value, isSnoozed\)\)/)
  assert.match(filter, /filterByArchive\(filteredRuns\.value, archiveView\.value, isSnoozed\)/)
  assert.match(filter, /fallbackArchiveView\(view, sides\)/)
})

test('every tab label has an English and a Vietnamese text; the old toggle labels are gone', () => {
  for (const lang of ['en', 'vi']) {
    const run = json(`i18n/locales/${lang}/run.json`)
    for (const k of ['tabHistory', 'tabArchived']) assert.ok(run.archive[k], `${lang} run.archive.${k}`)
    for (const k of ['filter', 'backToHistory', 'empty']) assert.equal(run.archive[k], undefined, `${lang} run.archive.${k}`)
  }
})
