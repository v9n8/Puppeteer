// Unit tests for lib/unseenRuns.ts: the History "done, not seen" dot and the
// macOS Dock badge (CA-40).
// Run: node --test src/lib/__tests__/unseenRuns.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { isUnseenDone, liveRunIdsOfProject, unseenRunIds } from '../unseenRuns.ts'
import { runningRows } from '../runningSessions.ts'

const live = (runId, o = {}) => ({
  runId, projectId: 'p1', status: 'done', permissionQueue: [], notifyDone: true, endReason: null, stuck: false, entries: [], ...o,
})
const meta = (obj) => ({ get: (id) => obj[id] })
const perm = { tool_name: 'Bash', tool_input: { command: 'ls' } }
const noMeta = meta({})

test('(a) a finished run the user has not opened is unseen', () => {
  assert.equal(isUnseenDone(live('a'), noMeta), true)
  assert.equal(isUnseenDone(live('b', { status: 'error' }), noMeta), true)
})

test('(b) a running run is not', () => {
  assert.equal(isUnseenDone(live('a', { status: 'running' }), noMeta), false)
})

test('(c) a run asking for a permission is not', () => {
  assert.equal(isUnseenDone(live('a', { permissionQueue: [perm] }), noMeta), false)
})

test('(d) a conductor worker is not: its conductor reports for it', () => {
  assert.equal(isUnseenDone(live('w'), meta({ w: { conductor_run_id: 'c' } })), false)
})

test('(e) after markSeen (notifyDone cleared) it is not', () => {
  assert.equal(isUnseenDone(live('a', { notifyDone: false }), noMeta), false)
})

test('unseenRunIds counts every unseen run of a live map, once', () => {
  const sessions = new Map([
    ['a', live('a')],
    ['b', live('b', { status: 'running' })],
    ['c', live('c', { status: 'stopped' })],
    ['w', live('w')],
    ['s', live('s', { notifyDone: false })],
  ])
  const ids = unseenRunIds(sessions.values(), meta({ w: { conductor_run_id: 'c' } }))
  assert.deepEqual([...ids].sort(), ['a', 'c'])
  assert.equal(unseenRunIds([], noMeta).size, 0)
})

test('a conductor whose worker still runs or waits is not unseen yet', () => {
  const m = meta({ w: { conductor_run_id: 'c' } })
  assert.deepEqual([...unseenRunIds([live('c'), live('w', { status: 'running', notifyDone: false })], m)], [])
  assert.deepEqual([...unseenRunIds([live('c'), live('w', { notifyDone: false, permissionQueue: [perm] })], m)], [])
  assert.deepEqual([...unseenRunIds([live('c'), live('w', { notifyDone: false })], m)], ['c'])
})

test('the rule matches the Running screen\'s "just finished, not seen yet" row', () => {
  const rec = (o = {}) => ({
    project_id: 'p1', status: 'done', engine: 'claude', model: null, started_at: null,
    created_at: '2026-01-01T00:00:00Z', title: null, run_type: 'session', ref_number: null, ...o,
  })
  const projects = [{ id: 'p1', name: 'P' }]
  for (const status of ['running', 'done', 'error']) {
    for (const notifyDone of [true, false]) {
      for (const permissionQueue of [[], [perm]]) {
        for (const worker of [null, 'running', 'done']) {
          const sessions = [live('r', { status, notifyDone, permissionQueue })]
          const m = { r: rec() }
          if (worker) {
            sessions.push(live('w', { status: worker, notifyDone: false }))
            m.w = rec({ conductor_run_id: 'r' })
          }
          const row = runningRows(sessions, meta(m), projects).find((x) => x.runId === 'r')
          assert.equal(
            unseenRunIds(sessions, meta(m)).has('r'),
            row?.unseen ?? false,
            `${status} notify=${notifyDone} perms=${permissionQueue.length} worker=${worker}`,
          )
        }
      }
    }
  }
})

const SRC = new URL('../../', import.meta.url).pathname
const read = (file) => readFileSync(SRC + file, 'utf8')

test('History rows show the dot, the main window keeps the Dock badge', () => {
  assert.match(read('components/sessions/RunSessionRail.vue'), /<HistoryUnseenDot :run-id="run\.id" \/>/)
  const app = read('App.vue')
  const main = app.indexOf('if (!isPopoutWindow && !isSessionWindow) {')
  assert.notEqual(main, -1)
  assert.ok(app.indexOf('useUnseenBadge()', main) > main, 'useUnseenBadge() not in the main-window block')
  const badge = read('composables/useUnseenBadge.ts')
  assert.match(badge, /setBadgeCount\(n \|\| undefined\)/)
  assert.match(badge, /isRemoteMode\(\)/)
  const caps = JSON.parse(readFileSync(new URL('../../../src-tauri/capabilities/default.json', import.meta.url), 'utf8'))
  assert.ok(caps.permissions.includes('core:window:allow-set-badge-count'))
})

test('the Dock badge is macOS only and a failed call does not turn it off for good', () => {
  const badge = read('composables/useUnseenBadge.ts')
  assert.match(badge, /if \(!IS_MAC \|\| isRemoteMode\(\)\) return/)
  assert.doesNotMatch(badge, /unsupported/)
  assert.match(badge, /now - lastWarnAt < WARN_INTERVAL_MS/)
})

test('a trashed project drops its live sessions, and only those', () => {
  const sessions = [live('a'), live('b', { projectId: 'p2' }), live('c')]
  assert.deepEqual(liveRunIdsOfProject(sessions, 'p1'), ['a', 'c'])
  assert.deepEqual(liveRunIdsOfProject(sessions, 'p3'), [])
})

test('"Clear all" and "Move project to Trash" discard the trashed runs\' live sessions', () => {
  const overview = read('components/projects/ProjectOverview.vue')
  assert.match(overview, /for \(const id of trashed\) live\.discard\(id\)/)
  assert.match(
    overview,
    /await store\.removeProject\(project\.id\)\s*for \(const id of liveRunIdsOfProject\(live\.sessions\.values\(\), project\.id\)\) live\.discard\(id\)/,
  )
})
