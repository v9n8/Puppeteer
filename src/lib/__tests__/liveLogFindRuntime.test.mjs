// Runtime test for the live pane's prompt rescan on ⌘F hits (useLiveLogFind):
// the real composable, loaded through Vite for the `@/` alias, its core / RunLog
// inputs as plain refs. A hit list that may hold a prompt sent since the scan
// reads the prompts again, once per run, prompt count and prompts awaiting their echo.
//
// Run: node --test src/lib/__tests__/liveLogFindRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { effectScope, nextTick, ref, shallowRef } from 'vue'
import { startVite } from './codexContextRuntime/vite.mjs'

const T = { timeout: 120_000 }
let vite, useLiveLogFind
before(async () => {
  vite = await startVite()
  ;({ useLiveLogFind } = await vite.load('src/components/sessions/useLiveLogFind.ts'))
}, T)
after(async () => {
  await vite?.close()
})

// A scan of 3 prompts (bytes 0, 100, 200), then a prompt sent since (label only).
const SCANNED = [{ label: 'p1', offset: 0 }, { label: 'p2', offset: 100 }, { label: 'p3', offset: 200 }]

function mount({ history = false, runId = 'run-1' } = {}) {
  const reads = []
  const core = { currentRunId: ref(runId), liveEntries: ref([]) }
  const log = {
    logHits: shallowRef([]),
    navTurns: ref([...SCANNED, { label: 'p4' }]),
    isViewingHistory: ref(history),
    loadSessionTurns: async (id) => { reads.push(id) },
  }
  const scope = effectScope()
  scope.run(() => useLiveLogFind(core, log))
  const found = async (...offsets) => {
    log.logHits.value = offsets.map((offset) => ({ offset, snippet: '' }))
    await nextTick()
  }
  return { core, log, reads, found, stop: () => scope.stop() }
}

test('a hit past the scan reads the prompts again once per run and prompt count', T, async () => {
  const m = mount()
  await m.found(50, 250)
  assert.deepEqual(m.reads, ['run-1'])
  await m.found(260)
  assert.deepEqual(m.reads, ['run-1'], 'searching again with no prompt sent reads nothing')
  m.log.navTurns.value = [...m.log.navTurns.value, { label: 'p5' }]
  await m.found(260)
  assert.deepEqual(m.reads, ['run-1', 'run-1'], 'a prompt sent since allows one more read')
  m.core.currentRunId.value = 'run-2'
  await m.found(260)
  assert.deepEqual(m.reads, ['run-1', 'run-1', 'run-2'], 'another run has its own lock')
  m.stop()
})

test('hits before the last scanned prompt read nothing and keep the next read open', T, async () => {
  const m = mount()
  await m.found(50, 150)
  assert.deepEqual(m.reads, [])
  await m.found(250)
  assert.deepEqual(m.reads, ['run-1'])
  m.stop()
})

test('the history pane and no run read nothing', T, async () => {
  for (const opts of [{ history: true }, { runId: null }]) {
    const m = mount(opts)
    await m.found(250)
    assert.deepEqual(m.reads, [], JSON.stringify(opts))
    m.stop()
  }
})

test('a prompt awaiting its echo allows one more read once the echo lands', T, async () => {
  const m = mount()
  m.core.liveEntries.value = [{ kind: 'user', text: 'p4', echoPending: true }]
  await m.found(250)
  assert.deepEqual(m.reads, ['run-1'])
  await m.found(260)
  assert.deepEqual(m.reads, ['run-1'], 'still awaiting its echo: nothing new to read')
  delete m.core.liveEntries.value[0].echoPending
  await m.found(260)
  assert.deepEqual(m.reads, ['run-1', 'run-1'], 'the echo landed: one more read')
  await m.found(270)
  assert.deepEqual(m.reads, ['run-1', 'run-1'], 'nothing changed since: nothing read')
  m.stop()
})

test('a prompt whose echo never lands reads nothing more per search', T, async () => {
  const m = mount()
  m.core.liveEntries.value = [{ kind: 'user', text: 'p4', echoPending: true }]
  for (const at of [250, 260, 270]) await m.found(at)
  assert.deepEqual(m.reads, ['run-1'])
  m.stop()
})
