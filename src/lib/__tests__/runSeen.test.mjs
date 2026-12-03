// Reading a run across windows (UX-106, FX-19). Every window gets each change
// of a run's unread mark from the backend (`run:unread`), so no window relays
// "I showed this run" to another any more.
// Run: node --test src/lib/__tests__/runSeen.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'

const SRC = new URL('../../', import.meta.url).pathname
const read = (file) => readFileSync(SRC + file, 'utf8')

test('no window relays run:seen: set_run_unread already tells every window', () => {
  assert.equal(existsSync(SRC + 'lib/runSeen.ts'), false)
  assert.doesNotMatch(read('components/sessions/useSeenWhileViewing.ts'), /runSeen|run:seen/)
  assert.doesNotMatch(read('composables/useMainWindowEvents.ts'), /runSeen|run:seen/)
})

test('a mark by hand holds in every window that gets it (FX-19)', () => {
  const store = read('stores/unreadRuns.ts')
  assert.match(store, /if \(p\.unread && p\.held\) held\.add\(p\.run_id\)/)
})

test('focusing a run already in its pop-out marks it seen in this window', () => {
  const sites = [
    'composables/useMainWindowEvents.ts',
    'composables/usePaletteItems.ts',
    'components/running/BackgroundProcessesTab.vue',
  ]
  for (const file of sites) {
    assert.match(read(file), /await focusSessionWindow\(runId\)\)+ \{\s*live\.markSeen\(runId\)\s*return/, file)
  }
})
