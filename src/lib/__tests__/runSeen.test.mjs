// Unit tests for lib/runSeen.ts: a run seen in its session pop-out clears the
// main window's "finished, not seen yet" flag too (Dock badge, History dot).
// Run: node --test src/lib/__tests__/runSeen.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { RUN_SEEN, listenRunSeen, notifyRunSeen } from '../runSeen.ts'

const SRC = new URL('../../', import.meta.url).pathname
const read = (file) => readFileSync(SRC + file, 'utf8')

test('the main window marks seen each run a pop-out reports, and returns the unlisten', async () => {
  let handler
  const seen = []
  const unlisten = () => {}
  const got = await listenRunSeen(async (name, h) => { assert.equal(name, RUN_SEEN); handler = h; return unlisten }, (id) => seen.push(id))
  assert.equal(got, unlisten)
  handler({ payload: { run_id: 'r1' } })
  handler({ payload: {} })
  handler({ payload: null })
  assert.deepEqual(seen, ['r1'])
})

test('a pop-out emits the run id', async () => {
  const sent = []
  await notifyRunSeen(async (n, p) => { sent.push([n, p]) }, 'r1')
  assert.deepEqual(sent, [[RUN_SEEN, { run_id: 'r1' }]])
})

test('a failing emit is logged, not thrown', async () => {
  const warn = console.warn
  let n = 0
  console.warn = () => { n++ }
  try {
    await notifyRunSeen(async () => { throw new Error('no bus') }, 'r1')
  } finally {
    console.warn = warn
  }
  assert.equal(n, 1)
})

test('the session pop-out reports the run it shows; the main window listens', () => {
  const seen = read('components/sessions/useSeenWhileViewing.ts')
  assert.match(seen, /if \(isSessionWindow && !isRemoteMode\(\)\) void notifyRunSeen\(emit, id\)/)
  const main = read('composables/useMainWindowEvents.ts')
  assert.match(main, /listenRunSeen\(listen, \(runId\) => \{\s*if \(useUnreadRunsStore\(\)\.isUnread\(runId\)\) live\.markSeen\(runId\)/)
  assert.match(main, /unlistenRunSeen\?\.\(\)/)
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
