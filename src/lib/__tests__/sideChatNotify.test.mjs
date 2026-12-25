// Unit tests for lib/sideChatNotify.ts (SE-12: a side chat's permission prompt
// notifies as its main session; the dock and the tray fold it into that row).
// Run: node --test src/lib/__tests__/sideChatNotify.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  clearSideOfPrompts, foldSideChatPending, notifyTargetFor, revealSideChatTab, sideChatMainBySide, sideChatPanels,
  sideChatPanelsWith, sideChatRevealStep, sideChatShowing,
} from '../sideChatNotify.ts'

const at = (over) => ({ runId: 'r', sideOf: null, activeRunId: null, sideShown: false, focused: true, ...over })

test('a normal session: notified unless it is the one on screen', () => {
  assert.deepEqual(notifyTargetFor(at({ activeRunId: 'other' })), { runId: 'r', sideRunId: null })
  assert.equal(notifyTargetFor(at({ activeRunId: 'r' })), null)
  // The window being unfocused does not change the old rule.
  assert.equal(notifyTargetFor(at({ activeRunId: 'r', focused: false })), null)
})

test('a side chat: quiet only while its main session, its panel and the window are all in view', () => {
  const side = (over) => notifyTargetFor(at({ runId: 'side', sideOf: 'main', activeRunId: 'main', sideShown: true, ...over }))
  assert.equal(side({}), null)
  const toMain = { runId: 'main', sideRunId: 'side' }
  assert.deepEqual(side({ focused: false }), toMain)
  assert.deepEqual(side({ sideShown: false }), toMain)
  assert.deepEqual(side({ activeRunId: 'other' }), toMain)
  assert.deepEqual(side({ activeRunId: null }), toMain)
  // Never the hidden side run itself, even when it were the route's run.
  assert.deepEqual(side({ activeRunId: 'side', sideShown: false }), toMain)
})

test('side chats are known from the backend flag, then from the open panels', () => {
  const sessions = [
    { runId: 'main', permissionQueue: [] },
    // After a restart the store has no panel for it: the prompt still says whose it is.
    { runId: 'side-a', permissionQueue: [{ side_of_run_id: 'main' }] },
    { runId: 'plain', permissionQueue: [{ side_of_run_id: null }, {}] },
  ]
  const panels = [['m2', ['side-b']], ['m3', []]]
  const by = sideChatMainBySide(sessions, panels)
  assert.deepEqual([...by].sort(), [['side-a', 'main'], ['side-b', 'm2']])
  assert.equal(by.has('plain'), false)
  assert.equal(by.has('main'), false)
})

// A panel with two side chat tabs (SE-08): `a` shown, `b` in the background, `c` still forking.
const panel = (over = {}) => ({
  tabs: [{ key: 'a', side: { id: 'side-a' } }, { key: 'b', side: { id: 'side-b' } }, { key: 'c', side: null }],
  activeKey: 'a', visible: true, focusSeq: 0, ...over,
})

test('a side chat is shown only while the panel is visible and its tab is the active one', () => {
  assert.equal(sideChatShowing(panel(), 'side-a'), true)
  // A background tab is not looked at: its prompt notifies.
  assert.equal(sideChatShowing(panel(), 'side-b'), false)
  assert.equal(sideChatShowing(panel({ visible: false }), 'side-a'), false)
  assert.equal(sideChatShowing(panel({ activeKey: null }), 'side-a'), false)
  assert.equal(sideChatShowing(undefined, 'side-a'), false)
})

test('notification of a background tab selects that tab and shows the panel', () => {
  const st = panel({ visible: false })
  assert.equal(revealSideChatTab(st, 'side-b'), true)
  assert.deepEqual([st.activeKey, st.visible, st.focusSeq], ['b', true, 1])
  assert.equal(sideChatShowing(st, 'side-b'), true)
  // A side chat no tab has (archived meanwhile): the panel stays as it was.
  const other = panel({ visible: false })
  assert.equal(revealSideChatTab(other, 'gone'), false)
  assert.deepEqual([other.activeKey, other.visible, other.focusSeq], ['a', false, 0])
})

test('a click on a side chat a session merge moved onto loaded tabs: list again, then select its tab', () => {
  const step = (over) => sideChatRevealStep({ loaded: true, hasTab: false, listed: false, canRelist: true, ...over })
  // Loaded tabs without it: list again (not drop).
  assert.equal(step({}), 'relist')
  // The list added its tab: select it.
  assert.equal(step({ hasTab: true, listed: true }), 'select')
  assert.equal(step({ hasTab: true }), 'select')
  // A fork being made: its side chat would show twice; wait until it is made.
  assert.equal(step({ canRelist: false }), 'wait')
  // A fresh list lacks it too (archived meanwhile): the click is forgotten.
  assert.equal(step({ listed: true }), 'drop')
})

test('a click whose tabs could not be listed waits for a list that works (never dropped)', () => {
  const step = (over) => sideChatRevealStep({ loaded: false, hasTab: false, listed: false, canRelist: true, ...over })
  assert.equal(step({}), 'load')
  // A failed list leaves the tabs unloaded: still `load`, even after a list was tried.
  assert.equal(step({ listed: true }), 'load')
  // The next list that works: the tab is selected.
  assert.equal(step({ loaded: true, hasTab: true, listed: true }), 'select')
})

test('the panels name the side chat of every tab, a forking tab none', () => {
  const byMain = new Map([['main', panel()], ['m2', panel({ tabs: [] })]])
  assert.deepEqual(sideChatPanels(byMain), [['main', ['side-a', 'side-b']], ['m2', []]])
  const by = sideChatMainBySide([], sideChatPanels(byMain))
  assert.deepEqual([...by].sort(), [['side-a', 'main'], ['side-b', 'main']])
})

test('dock and tray: a side chat has no row; its prompts count on its main session', () => {
  const row = (runId, pending, extra = {}) => ({ runId, projectId: 'p', pending, ...extra })
  const fallback = (runId, projectId) => row(runId, 0, { projectId, made: true })
  const by = new Map([['side-a', 'main'], ['side-b', 'idle'], ['side-c', 'main']])
  const out = foldSideChatPending(
    [row('main', 1, { status: 'running' }), row('side-a', 2), row('other', 0), row('side-b', 1), row('side-c', 0)],
    by,
    fallback,
  )
  assert.deepEqual(out, [
    row('main', 3, { status: 'running' }),
    row('other', 0),
    // A main session with no row of its own gets one for its side chat's prompt.
    row('idle', 1, { made: true }),
  ])
  // A side chat only running (no prompt) adds nothing.
  assert.deepEqual(foldSideChatPending([row('side-c', 0)], by, fallback), [])
  assert.deepEqual(foldSideChatPending([row('x', 0)], new Map(), fallback), [row('x', 0)])
})

test('wiring: the notifier, the dock and the tray use these rules', async () => {
  const { readFileSync } = await import('node:fs')
  const src = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
  const notifier = src('../../components/PermissionNotifier.vue')
  assert.equal(notifier.match(/notifyTargetFor\(\{/g)?.length, 2, 'first alert and reminder')
  assert.match(notifier, /req\.side_of_run_id \?\? bySide\.get\(runId\)/)
  // The side → main map is built once per recompute of the pending list, not per session.
  const pending = notifier.slice(notifier.indexOf('const pending = computed'), notifier.indexOf('function projectName('))
  assert.match(pending, /const bySide = mainBySide\(\)[\s\S]*live\.sessions\.forEach/)
  assert.match(pending, /sideOf\(s\.runId, req, bySide\)/)
  assert.match(notifier, /sideRunId: target\.sideRunId/)
  assert.match(notifier, /\(await navigateToRun\(projectId, runId\)\) && sideRunId\) sideChats\.reveal\(runId, sideRunId\)/)
  for (const rel of ['../../composables/useActiveRunRows.ts', '../tray.ts']) {
    assert.match(src(rel), /foldSideChatPending\(/, rel)
    assert.doesNotMatch(src(rel), /withoutSideChats\(/, rel)
  }
  // A click the store could not apply: listed (first load, or again after a merge) then selected; a failed list keeps it.
  const hook = src('../../components/sessions/useSideChat.ts')
  const settle = hook.slice(hook.indexOf('async function settleReveal('), hook.indexOf('async function tryOpen('))
  assert.match(settle, /sideChatRevealStep\(\{/)
  assert.match(settle, /canRelist: !!st && sideChatCanRelist\(st\.tabs\)/)
  assert.match(settle, /if \(step === 'select'\) \{\s*store\.reveal\(mainRunId, sideRunId\)/)
  assert.match(settle, /if \(step === 'drop'\) \{\s*store\.dropReveal\(mainRunId\)/)
  assert.match(settle, /step === 'load' \? !\(await loaded\(mainRunId\)\) : !\(await relist\(mainRunId, st!\)\)\) return/)
  assert.match(hook, /async function relist\(mainRunId: string, st: SideChatState\): Promise<boolean>/)
  assert.match(hook, /store\.reveals\.has\(id\) \? \(\[id, store\.reveals\.get\(id\), !st \|\| sideChatCanRelist\(st\.tabs\)\] as const\)/)
  // The store: every tab's side chat, the active tab only for "shown", a click selects the tab.
  const store = src('../../stores/sideChats.ts')
  // A panel in its own window (SE-41) counts through its mirror, `away`.
  assert.match(store, /const panels = computed\(\(\) => sideChatPanelsWith\(\[\.\.\.sideChatPanels\(byMain\), \.\.\.sideChatPanels\(away\)\], detached\)\)/)
  assert.match(store, /return sideChatShowing\(byMain\.get\(mainRunId\), sideRunId\)/)
  // A click selects its tab when one has it, else it is parked (tabs not loaded, or not listed yet).
  const reveal = store.slice(store.indexOf('function reveal('), store.indexOf('function dropReveal('))
  assert.match(reveal, /if \(st && revealSideChatTab\(st, sideRunId\)\) reveals\.delete\(mainRunId\)\s*else reveals\.set\(mainRunId, sideRunId\)/)
  assert.match(store, /const reveals = reactive\(new Map<string, string>\(\)\)/)
})

// SE-19: side chats attached after a webview reload, before any panel was loaded.
test('sideChatPanelsWith: a detached side chat folds into its main row', () => {
  const rows = [
    { runId: 's1', projectId: 'p', pending: 0 },
    { runId: 's2', projectId: 'p', pending: 1 },
  ]
  const by = sideChatMainBySide([], sideChatPanelsWith([], new Map([['s1', 'm'], ['s2', 'm']])))
  const fallback = (runId, projectId) => ({ runId, projectId, pending: 0 })
  assert.deepEqual(foldSideChatPending(rows, by, fallback), [{ runId: 'm', projectId: 'p', pending: 1 }])
})

test('sideChatPanelsWith: a loaded panel comes first and wins', () => {
  const panels = [['m', ['s1']]]
  const out = sideChatPanelsWith(panels, new Map([['s1', 'other'], ['s2', 'm']]))
  assert.deepEqual(out, [['m', ['s1']], ['other', ['s1']], ['m', ['s2']]])
  const by = sideChatMainBySide([], out)
  assert.equal(by.get('s1'), 'm')
  assert.equal(by.get('s2'), 'm')
  assert.deepEqual(sideChatPanelsWith(panels, new Map()), panels)
})

test('clearSideOfPrompts: a kept side chat notifies as itself', () => {
  const session = { runId: 'k', permissionQueue: [{ side_of_run_id: 'm' }, { side_of_run_id: 'm' }] }
  assert.equal(sideChatMainBySide([session], []).get('k'), 'm')
  clearSideOfPrompts(session.permissionQueue)
  assert.equal(sideChatMainBySide([session], []).has('k'), false)
  // On screen: no notice; elsewhere: it opens the kept session itself.
  assert.equal(notifyTargetFor(at({ runId: 'k', activeRunId: 'k' })), null)
  assert.deepEqual(notifyTargetFor(at({ runId: 'k', activeRunId: 'm' })), { runId: 'k', sideRunId: null })
  clearSideOfPrompts([])
})

test('reload and keep wiring: detached side chats, the lookup before the attach, the flag cleared on keep', async () => {
  const { readFileSync } = await import('node:fs')
  const src = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
  const store = src('../../stores/sideChats.ts')
  assert.match(store, /const detached = reactive\(new Map<string, string>\(\)\)/)
  assert.match(store, /const ids = computed\(\(\) => new Set\(\[\.\.\.sideChatIds\(byMain\.values\(\)\), \.\.\.sideChatIds\(away\.values\(\)\), \.\.\.detached\.keys\(\)\]\)\)/)
  assert.match(store, /invoke<SideChat\[\]>\('side_chat_by_ids', \{ ids: runIds \}\)/)
  assert.match(store, /await invoke<void>\('side_chat_keep', \{ runId: sideRunId \}\)[^}]*detached\.delete\(sideRunId\)/)
  const events = src('../../composables/useMainWindowEvents.ts')
  const reattach = events.slice(events.indexOf('async function reattachLiveRuns('), events.indexOf('onBeforeUnmount('))
  const note = reattach.indexOf('sideChats.noteDetached(s.id, s.main_run_id)')
  assert.ok(note > reattach.indexOf('await sideChats.byIds(ids)'), 'looked up first')
  assert.ok(note < reattach.indexOf('live.activate(s.id, s.project_id)'), 'noted before any attach')
  assert.match(reattach, /resolveRunProjects\(\s*rest,/)
  const hook = src('../../components/sessions/useSideChat.ts')
  const keep = hook.slice(hook.indexOf('async function keep('), hook.indexOf('function bringBack('))
  assert.ok(keep.indexOf('clearSideOfPrompts(live.sessions.get(s.id)?.permissionQueue ?? [])') > keep.indexOf('await store.keep(s.id)'))
  assert.ok(keep.indexOf('clearSideOfPrompts(') > keep.indexOf('showError(e)'), 'a failed keep clears nothing')
  // SE-47: the kept session opens at once, only after the fork succeeded and History was refreshed;
  // in the side chat's own window (it may close with its last tab) the main window does it on `kept`.
  const at = (needle) => {
    const i = keep.indexOf(needle)
    assert.ok(i >= 0, needle)
    return i
  }
  const open = at('if (!handedOver) await openKeptSession({ projectId: s.project_id, runId: s.id }, from)')
  assert.ok(open > at('showError(e)'), 'a failed keep opens nothing')
  assert.ok(open > at('await runsStore.fetchRuns(s.project_id)'), 'History lists it first')
  assert.ok(at('const handedOver = await win.kept(from.runId, s.id, s.project_id)') < at('dropTab(st, at.key)'), 'the window hands it over before its last tab can close it')
  // Handed over only from the side chat window, and only once sent: otherwise this window opens it (or says it is in History).
  const winSrc = src('../../components/sessions/useSideChatWindow.ts')
  const kept = winSrc.slice(winSrc.indexOf('function kept('), winSrc.indexOf('function bind('))
  assert.match(kept, /if \(!inWindow\) return Promise\.resolve\(false\)\s*return emit\(EV\.kept, \{ mainRunId: id, sideRunId, projectId \}\)\.then\(\(\) => true, \(e\) => \{\s*console\.warn\('side chat window: kept', e\)\s*return false/)
  assert.ok(at('const from = { projectId: session.projectId.value, runId: currentRunId.value ?? \'\' }') < at('await store.keep(s.id)'), 'the session it came from, read before anything moves')
  const host = src('../sideChatWindowHost.ts')
  const onKept = host.slice(host.indexOf('await listen(EV.kept,'), host.indexOf('await listen(EV.revealRequest,'))
  assert.ok(onKept.indexOf('await openKeptSession({ projectId: p.projectId, runId: p.sideRunId }, { projectId: p.projectId, runId: p.mainRunId })') > onKept.indexOf('await useRunsStore().fetchRuns(p.projectId)'))
  assert.ok(onKept.indexOf('await useRunsStore().fetchRuns(p.projectId)') > 0)
  // Not sent: the old toast (it is in History); sent: a toast whose Back opens the session it came from.
  const helper = src('../sideChatKeep.ts')
  assert.match(helper, /emit<WindowOpenRun>\(WINDOW_OPEN_RUN, \{ projectId, runId \}\)\.then\(\(\) => true, \(e\) => \{\s*console\.warn\('side chat: opening a session failed', runId, e\)\s*return false/)
  assert.match(helper, /if \(!\(await openRun\(kept\)\)\) return void toast\.success\(t\('run\.sideChat\.kept'\)\)/)
  assert.match(helper, /toast\.success\(t\('run\.sideChat\.keptOpened'\), 6000, \{ label: t\('common\.back'\), run: \(\) => void openRun\(from\) \}\)/)
  for (const lang of ['en', 'vi']) {
    const msgs = JSON.parse(src(`../../i18n/locales/${lang}/run.json`))
    assert.ok(msgs.sideChat.keptOpened && msgs.sideChat.kept, lang)
  }
})

test('a side chat shown in its own focused window does not notify; elsewhere it does', () => {
  const side = (over) => notifyTargetFor(at({ runId: 'side', sideOf: 'main', activeRunId: 'other', sideShown: false, ...over }))
  assert.equal(side({ shownElsewhere: true }), null)
  // The main window focused on the main session, its panel in the window: still one notice.
  assert.deepEqual(side({ activeRunId: 'main', shownElsewhere: false }), { runId: 'main', sideRunId: 'side' })
  // Not a side chat: the flag changes nothing.
  assert.deepEqual(notifyTargetFor(at({ activeRunId: 'other', shownElsewhere: true })), { runId: 'r', sideRunId: null })
})
