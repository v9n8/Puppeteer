// Unit tests for lib/tabDiscard.ts (which file tabs hold edits a close would drop).
// Run: node --test src/lib/__tests__/tabDiscard.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { dirtyKey, dirtyAmong, dirtyKeysOfRuns, dirtyOfRuns, keysToAsk, runsLeftByRoute, tabsClosedByOthers } from '../tabDiscard.ts'
import { emptyState, openTab, togglePin } from '../sessionTabs.ts'

const A = 'file:a.ts'
const B = 'file:b.ts'

test('dirtyAmong: a dirty tab needs a confirm, a clean one does not', () => {
  const dirty = new Set([dirtyKey('r1', A)])
  assert.deepEqual(dirtyAmong('r1', [A], dirty), [A])
  assert.deepEqual(dirtyAmong('r1', [B], dirty), [])
  assert.deepEqual(dirtyAmong('r1', [], dirty), [])
})

test('dirtyAmong: edits of another Session do not count', () => {
  assert.deepEqual(dirtyAmong('r2', [A], new Set([dirtyKey('r1', A)])), [])
})

test('tabsClosedByOthers: everything but the kept tab and the pinned ones', () => {
  let s = emptyState()
  for (const p of ['a.ts', 'b.ts', 'c.ts', 'd.ts']) s = openTab(s, p, null)
  s = togglePin(s, 'file:d.ts')
  assert.deepEqual(tabsClosedByOthers(s, 'file:a.ts'), ['file:b.ts', 'file:c.ts'])
})

test('close others with one dirty tab among them asks once, for that tab only', () => {
  let s = emptyState()
  for (const p of ['a.ts', 'b.ts', 'c.ts']) s = openTab(s, p, null)
  const dirty = new Set([dirtyKey('r1', 'file:c.ts')])
  assert.deepEqual(dirtyAmong('r1', tabsClosedByOthers(s, 'file:a.ts'), dirty), ['file:c.ts'])
  // The kept tab's own edits are not at risk.
  assert.deepEqual(dirtyAmong('r1', tabsClosedByOthers(s, 'file:c.ts'), dirty), [])
})

test('dirtyOfRuns: closing a project tab asks for the unsaved tabs of its own Sessions only', () => {
  const dirty = new Set([dirtyKey('r1', A), dirtyKey('r2', B), dirtyKey('r1', 'file:x|y.ts')])
  const ofProject = (runId) => runId === 'r1'
  assert.deepEqual(dirtyOfRuns(dirty, ofProject), [A, 'file:x|y.ts'])
  assert.deepEqual(dirtyOfRuns(dirty, () => false), [])
  assert.deepEqual(dirtyOfRuns(new Set(), ofProject), [])
})

const runRoute = (projectId, runId) => runId
  ? { name: 'project-run-detail', params: { projectId, runId } }
  : { name: 'project-run', params: { projectId } }

test('runsLeftByRoute: leaving a Session with a dirty tab asks; staying on it does not', () => {
  const dirty = new Set([dirtyKey('r1', A)])
  const from = runRoute('p1', 'r1')
  // Another Session of the Project, another Project, another screen.
  assert.deepEqual(dirtyOfRuns(dirty, runsLeftByRoute(from, runRoute('p1', 'r2'))), [A])
  assert.deepEqual(dirtyOfRuns(dirty, runsLeftByRoute(from, runRoute('p2', 'r9'))), [A])
  assert.deepEqual(dirtyOfRuns(dirty, runsLeftByRoute(from, runRoute('p2'))), [A])
  assert.deepEqual(dirtyOfRuns(dirty, runsLeftByRoute(from, { name: 'settings-section', params: { section: 'about' } })), [A])
  // The same Session (a search hit adds a query only), or the bare Project route that keeps it.
  assert.deepEqual(dirtyOfRuns(dirty, runsLeftByRoute(from, runRoute('p1', 'r1'))), [])
  assert.deepEqual(dirtyOfRuns(dirty, runsLeftByRoute(from, runRoute('p1'))), [])
})

test('runsLeftByRoute: no unsaved tab, no confirm', () => {
  assert.deepEqual(dirtyOfRuns(new Set(), runsLeftByRoute(runRoute('p1', 'r1'), { name: 'board', params: {} })), [])
})

test('dirtyKeysOfRuns: dropping the keys a Discard covered leaves nothing to ask again', () => {
  const dirty = new Set([dirtyKey('r1', A), dirtyKey('r2', B)])
  const leaving = (runId) => runId === 'r1'
  for (const key of dirtyKeysOfRuns(dirty, leaving)) dirty.delete(key)
  assert.deepEqual(dirtyOfRuns(dirty, leaving), [])
  assert.deepEqual([...dirty], [dirtyKey('r2', B)])
})

test('keysToAsk: a fetch that then needs a linked issue number asks once for the same edits', () => {
  const answered = new Set()
  const first = keysToAsk([dirtyKey('r1', A)], answered)
  assert.deepEqual(first, [dirtyKey('r1', A)])
  for (const key of first) answered.add(key)
  // The number completes the same fetch: nothing new to ask.
  assert.deepEqual(keysToAsk([dirtyKey('r1', A)], answered), [])
  // A file edited in between still asks, for that file only.
  assert.deepEqual(keysToAsk([dirtyKey('r1', A), dirtyKey('r1', B)], answered), [dirtyKey('r1', B)])
  assert.deepEqual(keysToAsk([dirtyKey('r1', A)], undefined), [dirtyKey('r1', A)])
})

// Static wiring: the repo has no router / view mount tests.
const src = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')

test('route changes ask in the last router guard, before the view unmounts', () => {
  const guard = src('../../components/sessions/useSessionLeaveGuard.ts')
  assert.match(guard, /router\.beforeResolve\(\(to, from\) => confirmLeave\(runsLeftByRoute\(from, to\)\)\)/)
  assert.match(guard, /onUnmounted\(/)
})

test('every in-view Session switch of the run screen goes through the leave guard', () => {
  const session = src('../../components/sessions/useRunSession.ts')
  assert.match(session, /useSessionLeaveGuard\(/)
  for (const name of ['loadRunLog', 'openSession', 'forkRun', 'handleNewSession', 'startNewEngineSession', 'doHandoff', 'handleSubmitLinkedIssue']) {
    assert.match(session, new RegExp(`\\b${name}: leave\\.`), name)
  }
  assert.match(session, /guardedFetch = leave\.guard<\[override\?: number\]>\(\s*historyList\.handleFetch,/)
  assert.match(session, /handleFetch: \(override\?: number\) => \{\s*fetchAnswered\.clear\(\)\s*return guardedFetch\(override\)/)
  // History opens and forks through the guarded log; the composer keeps the raw
  // loadRunLog, so a new session asked once up front is not asked again.
  assert.match(session, /useRunHistoryList\(core, conductor, guardedLog\)/)
  assert.match(session, /useRunComposer\(core, conductor, \{ \.\.\.log, forkRun: guardedLog\.forkRun \}, header\)/)
})

test('closing a project tab clears the flags it discarded, so the switch after it does not ask again', () => {
  const discard = src('../../composables/useTabDiscard.ts')
  assert.match(discard, /for \(const key of keys\) dirty\.delete\(key\)/)
})

// A path that creates a Session or pins a project tab before it navigates must
// ask first, else Cancel leaves the new Session or the moved tab behind; on
// Discard it drops the flags right before the push, so the router guard does
// not ask a second time.
const askedBefore = (file, fnStart, sideEffect, navigate = 'router.push(') => {
  const code = src(file)
  const body = code.slice(code.indexOf(fnStart))
  const ask = body.indexOf('confirmLeaveFirst(')
  assert.ok(ask >= 0, `${file}: ${fnStart} asks`)
  assert.ok(ask < body.indexOf(sideEffect), `${file}: ${fnStart} asks before ${sideEffect}`)
  const drop = body.indexOf('drop()')
  assert.ok(sideEffect && body.indexOf(sideEffect) < drop && drop < body.indexOf(navigate), `${file}: ${fnStart} drops the flags right before it navigates`)
}

test('a new session from another project tab or a task window asks before it is created', () => {
  askedBefore('../../composables/useProjectSwitcher.ts', 'async function createSessionIn', 'createSessionRun(')
  askedBefore('../../composables/useMainWindowEvents.ts', 'async function newSessionFromWindow', 'createSessionRun(', 'openRunFromTray(')
})

test('opening a run from the tray, a notification or the dock asks before it pins the project tab', () => {
  askedBefore('../../composables/useMainWindowEvents.ts', 'async function openRunFromTray', 'tabsStore.open(')
  askedBefore('../../components/PermissionNotifier.vue', 'async function navigateToRun', 'tabsStore.open(')
  askedBefore('../../composables/useActiveRunRows.ts', 'async function open(row', 'tabsStore.open(')
})

test('a fetch asks only once its input can switch Session, and the leave confirm names leaving', () => {
  const session = src('../../components/sessions/useRunSession.ts')
  assert.match(session, /detectedRef\.value \? null : onScreen\(\)/)
  assert.match(session, /linkedIssueNumber\(historyList\.linkedIssueInput\.value\) !== null \? null : onScreen\(\)/)
  const discard = src('../../composables/useTabDiscard.ts')
  assert.match(discard, /run\.sessionTabs\.leaveMessage/)
  assert.match(discard, /run\.sessionTabs\.discardMessage/)
})
