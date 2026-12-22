// Unit tests for lib/unseenRuns.ts: the History "done, not read" dot, the macOS
// Dock badge (CA-40) and the "is the user looking at it" rule (UX-106).
// Run: node --test src/lib/__tests__/unseenRuns.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { isUnseenDone, liveRunIdsOfProject, unseenRunIds, viewedRunId } from '../unseenRuns.ts'
import { runningRows } from '../runningSessions.ts'

const live = (runId, o = {}) => ({
  runId, projectId: 'p1', status: 'done', permissionQueue: [], endReason: null, stuck: false, entries: [], ...o,
})
const meta = (obj) => ({ get: (id) => obj[id] })
const sessions = (...list) => new Map(list.map((s) => [s.runId, s]))
const unread = (...ids) => new Map(ids.map((id) => [id, '2026-12-02T00:00:00Z']))
const perm = { tool_name: 'Bash', tool_input: { command: 'ls' } }
const noMeta = meta({})
const noLive = sessions()

test('(a) a finished run with unread_at is unseen, live or not (e.g. after a restart)', () => {
  assert.equal(isUnseenDone('a', unread('a'), sessions(live('a')), noMeta), true)
  assert.equal(isUnseenDone('b', unread('b'), sessions(live('b', { status: 'failed' })), noMeta), true)
  assert.equal(isUnseenDone('a', unread('a'), noLive, meta({ a: { status: 'done' } })), true)
})

test('a run neither live nor listed (e.g. moved to the Trash) is not', () => {
  assert.equal(isUnseenDone('a', unread('a'), noLive, noMeta), false)
  assert.equal(unseenRunIds(unread('a'), noLive, noMeta).size, 0)
})

test('(b) a running run is not, live or as its record says', () => {
  assert.equal(isUnseenDone('a', unread('a'), sessions(live('a', { status: 'running' })), noMeta), false)
  assert.equal(isUnseenDone('a', unread('a'), noLive, meta({ a: { status: 'running' } })), false)
})

test('(c) a run asking for a permission is not', () => {
  assert.equal(isUnseenDone('a', unread('a'), sessions(live('a', { permissionQueue: [perm] })), noMeta), false)
})

test('(d) a conductor worker is not: its conductor reports for it', () => {
  assert.equal(isUnseenDone('w', unread('w'), sessions(live('w')), meta({ w: { conductor_run_id: 'c' } })), false)
})

test('an archived run is put away: not counted, live or not, until it comes back (FX-19)', () => {
  const archived = meta({ a: { status: 'done', archived_at: '2026-12-03T00:00:00Z' } })
  assert.equal(isUnseenDone('a', unread('a'), noLive, archived), false)
  assert.equal(isUnseenDone('a', unread('a'), sessions(live('a')), archived), false)
  assert.equal(isUnseenDone('a', unread('a'), noLive, meta({ a: { status: 'done', archived_at: null } })), true)
})

test('(e) once read (no unread_at) it is not', () => {
  assert.equal(isUnseenDone('a', unread(), sessions(live('a')), noMeta), false)
})

test('unseenRunIds counts every unread run once, live or not', () => {
  const ids = unseenRunIds(
    unread('a', 'c', 'w', 'b', 'old', 'gone'),
    sessions(live('a'), live('b', { status: 'running' }), live('c', { status: 'stopped' }), live('w'), live('s')),
    meta({ w: { conductor_run_id: 'c' }, old: { status: 'done' } }),
  )
  assert.deepEqual([...ids].sort(), ['a', 'c', 'old'])
  assert.equal(unseenRunIds(unread(), noLive, noMeta).size, 0)
})

test('a conductor whose worker still runs or waits is not unseen yet', () => {
  const m = meta({ w: { conductor_run_id: 'c' } })
  assert.deepEqual([...unseenRunIds(unread('c'), sessions(live('c'), live('w', { status: 'running' })), m)], [])
  assert.deepEqual([...unseenRunIds(unread('c'), sessions(live('c'), live('w', { permissionQueue: [perm] })), m)], [])
  assert.deepEqual([...unseenRunIds(unread('c'), sessions(live('c'), live('w')), m)], ['c'])
  assert.equal(isUnseenDone('c', unread('c'), sessions(live('w', { status: 'running' })), m), false)
})

test('the user views a run only when it is open in a visible, focused window', () => {
  const doc = (hidden, focus) => ({ hidden, hasFocus: () => focus })
  assert.equal(viewedRunId('a', doc(false, true)), 'a')
  assert.equal(viewedRunId('a', doc(false, false)), null, 'another app has the focus')
  assert.equal(viewedRunId('a', doc(true, true)), null, 'window hidden')
  assert.equal(viewedRunId('a', doc(true, false)), null)
  assert.equal(viewedRunId(null, doc(false, true)), null, 'no run open')
  assert.equal(viewedRunId(undefined, doc(false, true)), null)
})

test('the rule matches the Running screen\'s "just finished, not seen yet" row', () => {
  const rec = (o = {}) => ({
    project_id: 'p1', status: 'done', engine: 'claude', model: null, started_at: null,
    created_at: '2026-01-01T00:00:00Z', title: null, run_type: 'session', ref_number: null, ...o,
  })
  const projects = [{ id: 'p1', name: 'P' }]
  for (const status of ['running', 'done', 'error']) {
    for (const isUnread of [true, false]) {
      for (const permissionQueue of [[], [perm]]) {
        for (const worker of [null, 'running', 'done']) {
          // stores/liveRuns derives `notifyDone` from the unread state.
          const list = [live('r', { status, permissionQueue, notifyDone: isUnread })]
          const m = { r: rec() }
          if (worker) {
            list.push(live('w', { status: worker, notifyDone: false }))
            m.w = rec({ conductor_run_id: 'r' })
          }
          const row = runningRows(list, meta(m), projects).find((x) => x.runId === 'r')
          assert.equal(
            unseenRunIds(isUnread ? unread('r') : unread(), sessions(...list), meta(m)).has('r'),
            row?.unseen ?? false,
            `${status} unread=${isUnread} perms=${permissionQueue.length} worker=${worker}`,
          )
        }
      }
    }
  }
})

const SRC = new URL('../../', import.meta.url).pathname
const read = (file) => readFileSync(SRC + file, 'utf8')

test('History rows show the dot and a bold title, the main window keeps the Dock badge', () => {
  const rail = read('components/sessions/RunSessionRail.vue')
  assert.match(rail, /const unseenIds = useUnseenRunIds\(\)/)
  assert.match(rail, /<HistoryUnseenDot v-if="unseenIds\.has\(run\.id\)" \/>/)
  assert.match(rail, /'font-semibold': unseenIds\.has\(run\.id\)/)
  const dot = read('components/sessions/HistoryUnseenDot.vue')
  assert.match(dot, /class="h-2 w-2 shrink-0 rounded-full bg-info"/, 'not the waiting marker\'s primary')
  assert.match(dot, /:aria-label="t\('run\.unseenDone'\)"/)
  assert.match(dot, /:title="t\('run\.unseenDone'\)"/)
  const app = read('App.vue')
  const main = app.indexOf('if (!isPopoutWindow && !isSessionWindow) {')
  assert.notEqual(main, -1)
  assert.ok(app.indexOf('useUnseenBadge()', main) > main, 'useUnseenBadge() not in the main-window block')
  const badge = read('composables/useUnseenBadge.ts')
  assert.match(badge, /setBadgeCount\(n \|\| undefined\)/)
  assert.match(badge, /isRemoteMode\(\)/)
  assert.match(badge, /useUnseenRunIds\(\)/)
  const caps = JSON.parse(readFileSync(new URL('../../../src-tauri/capabilities/default.json', import.meta.url), 'utf8'))
  assert.ok(caps.permissions.includes('core:window:allow-set-badge-count'))
})

test('the unread state is the one source: liveRuns derives notifyDone and markSeen clears it', () => {
  const store = read('stores/liveRuns.ts')
  assert.match(store, /get notifyDone\(\) \{ return unread\.isUnread\(runId\) \}/)
  assert.doesNotMatch(store, /\.notifyDone = /, 'no second flag written beside unread_at')
  assert.match(store, /function markSeen\(runId: string\) \{\s*unread\.markRead\(runId\)/)
  const runs = read('stores/runs.ts')
  assert.equal(runs.match(/useUnreadRunsStore\(\)\.syncFromList\(list\)/g)?.length, 2, 'fetchRuns and refreshMeta')
  const unreadStore = read('stores/unreadRuns.ts')
  assert.match(unreadStore, /invoke\('set_run_unread', \{ runId, unread: false \}\)/)
  assert.match(unreadStore, /listen<RunUnreadEvent>\(RUN_UNREAD_EVENT/)
  assert.match(unreadStore, /if \(isRemoteMode\(\)\) return/, 'a remote-desktop window leaves this machine\'s flag alone')
})

test('a run on screen is read only while its window is visible and focused', () => {
  const core = read('components/sessions/useRunSessionCore.ts')
  // The agents window (UX-119) shows none of the run's replies: it reads nothing.
  assert.match(core, /useSeenWhileViewing\(IS_AGENTS_WINDOW \? ref\(null\) : currentRunId\)/)
  const seen = read('components/sessions/useSeenWhileViewing.ts')
  assert.match(seen, /viewedRunId\(runId\.value, document\)/)
  for (const evt of ["'focus'", "'visibilitychange'"]) assert.ok(seen.includes(evt), evt)
  // Reading it goes through the store's markRead, which tells every window (FX-19).
  assert.match(seen, /if \(unread\.isUnread\(id\)\) live\.markSeen\(id\)/)
})

test('a trashed project drops its live sessions, and only those', () => {
  const list = [live('a'), live('b', { projectId: 'p2' }), live('c')]
  assert.deepEqual(liveRunIdsOfProject(list, 'p1'), ['a', 'c'])
  assert.deepEqual(liveRunIdsOfProject(list, 'p3'), [])
})

test('Stats › Sessions "Move to Trash" and "Move project to Trash" discard the trashed runs\' live sessions', () => {
  assert.match(read('components/stats/SessionsTab.vue'), /for \(const id of outcome\.moved_ids\) live\.discard\(id\)/)
  const overview = read('components/projects/ProjectOverview.vue')
  assert.match(
    overview,
    /await store\.removeProject\(project\.id\)\s*for \(const id of liveRunIdsOfProject\(live\.sessions\.values\(\), project\.id\)\) live\.discard\(id\)/,
  )
})
