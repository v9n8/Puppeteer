// The viewed run's re-read from disk (useViewedRunRefresh) and the rail's Sync
// that calls it (useSessionSync): a re-read that swaps the history window reads
// the prompt list once; an unchanged log, a live pane or a switched run read
// nothing. The composables run over Vue refs; the RunLog side is a fixture.
// Run: node --test src/lib/__tests__/viewedRunRefresh.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { ref, shallowRef } from 'vue'
import { useViewedRunRefresh } from '../../components/sessions/useViewedRunRefresh.ts'

// useSessionSync imports '@/lib/backendError', which node cannot resolve: load a
// copy with that import (and 'vue') made absolute.
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'viewed-run-refresh-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const syncFile = path.join(tmp, 'useSessionSync.ts')
fs.writeFileSync(syncFile, fs.readFileSync(new URL('../../components/sessions/useSessionSync.ts', import.meta.url), 'utf8')
  .replace("from '@/lib/backendError'", `from '${new URL('../backendError.ts', import.meta.url).href}'`)
  .replace("from 'vue'", `from '${new URL('../../../node_modules/vue/index.mjs', import.meta.url).href}'`))
const { useSessionSync } = await import(pathToFileURL(syncFile).href)

// What loadRunLog does to the pane.
const swap = (core, log) => { log.historyEntries.value = [{ kind: 'user', text: 'p12' }] }
const unchanged = () => {}
// clearHistoryView: the run is shown live.
const keptLive = (core, log) => {
  log.viewingLogRunId.value = null
  log.historyEntries.value = []
  log.historyHasStream.value = false
}
const switchedAway = (core, log) => {
  core.currentRunId.value = 'run-q'
  log.viewingLogRunId.value = 'run-q'
  log.historyEntries.value = [{ kind: 'user', text: 'q1' }]
}

// The history pane shows run R.
function mount({ status, reread = swap } = {}) {
  const loads = []
  const reads = []
  const core = {
    currentRunId: ref('run-r'),
    live: { get: (id) => (status && id === 'run-r' ? { status } : undefined) },
  }
  const log = {
    historyEntries: shallowRef([{ kind: 'user', text: 'p10' }]),
    historyHasStream: ref(true),
    viewingLogRunId: ref('run-r'),
    loadRunLog: async (id, opts) => {
      loads.push([id, opts])
      await reread(core, log)
    },
    loadSessionTurns: async (id) => { reads.push(id) },
  }
  return { core, log, loads, reads, ...useViewedRunRefresh(core, log) }
}

test('a re-read that swaps the history window reads the prompts once', async () => {
  const m = mount()
  await m.refreshViewedRun(true)
  assert.deepEqual(m.loads, [['run-r', { preferDisk: true, force: true }]])
  assert.deepEqual(m.reads, ['run-r'])
  await m.refreshViewedRun(false)
  assert.deepEqual(m.loads[1], ['run-r', { preferDisk: true, force: false }])
  assert.deepEqual(m.reads, ['run-r', 'run-r'], 'another swapped window reads again')
})

test('a focus and a sessions:changed re-read landing together read once', async () => {
  let release
  const gate = new Promise((resolve) => { release = resolve })
  let calls = 0
  // The first re-read is overtaken by the second, which swaps the window.
  const m = mount({ reread: async (core, log) => { if (++calls === 1) await gate; else swap(core, log) } })
  const first = m.refreshViewedRun(false)
  await m.refreshViewedRun(true)
  release()
  await first
  assert.deepEqual(m.reads, ['run-r'])
})

test('an unchanged log reads nothing', async () => {
  const m = mount({ reread: unchanged })
  await m.refreshViewedRun(true)
  assert.equal(m.loads.length, 1)
  assert.deepEqual(m.reads, [])
})

test('a running run is not re-read and a run kept live reads nothing', async () => {
  const running = mount({ status: 'running' })
  await running.refreshViewedRun(true)
  assert.deepEqual(running.loads, [])
  assert.deepEqual(running.reads, [])
  const kept = mount({ status: 'done', reread: keptLive })
  await kept.refreshViewedRun(false)
  assert.equal(kept.loads.length, 1)
  assert.deepEqual(kept.reads, [])
})

test('switching runs during the re-read reads nothing for the old run', async () => {
  const m = mount({ reread: switchedAway })
  await m.refreshViewedRun(true)
  assert.deepEqual(m.reads, [])
})

test('Sync re-reads the viewed run with force and reads its prompts once', async () => {
  const m = mount()
  const { syncSessions } = useSessionSync({
    t: (key) => key,
    toast: { success() {}, error() {}, info() {} },
    features: { isOn: () => true },
    projectId: ref('project-1'),
    runsStore: {
      reconcileClaudeSessions: async () => 1,
      reconcileCodexSessions: async () => 0,
      fetchRuns: async () => {},
      sortRuns() {},
    },
    refreshViewedRun: m.refreshViewedRun,
  })
  await syncSessions()
  assert.deepEqual(m.loads, [['run-r', { preferDisk: true, force: true }]])
  assert.deepEqual(m.reads, ['run-r'])
})
