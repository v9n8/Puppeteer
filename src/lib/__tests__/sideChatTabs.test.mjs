// Unit tests for the side chat tabs of lib/sideChat.ts (many side chats per session, SE-08).
// Run: node --test src/lib/__tests__/sideChatTabs.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { register } from 'node:module'

// sideChat.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const {
  addSideChatTab, newSideChatTab, removeSideChatTab, selectSideChatTab, sideChatActiveTab,
  sideChatCanAddTab, sideChatCanRelist, sideChatIds, sideChatMissingTabs, sideChatRestoredTabs, sideChatTabBack, sideChatTabHasTurn,
  sideChatTabId, sideChatTabNeighbour, sideChatTabTitle, sideChatTabsOnHide, sideChatTrashStep, sideChatSeed,
  sideChatResumeArgs,
} = await import('../sideChat.ts')

const picks = { model: 'claude-haiku-5', offModel: '', effort: 'low', account: 'acc-c', style: 'terse', mode: 'auto' }
const side = (id, prompt = null, over = {}) => ({
  id, main_run_id: 'm1', project_id: 'p1', engine: 'claude', status: 'done', session_id: null, title: null,
  from: 10, conversation: true, prompt, claude_account_id: null, codex_account_id: null, ...over,
})
const tab = (key, over = {}) => ({ ...newSideChatTab(key, picks, null), phase: 'open', ...over })
const keys = (tabs) => tabs.map((t) => t.key)
const ten = Array.from({ length: 10 }, (_, i) => tab(`t${i}`))

test('a new tab: the picks and mode it was given, opening until its fork returns', () => {
  const t = newSideChatTab('k1', picks)
  assert.deepEqual(t, {
    key: 'k1', side: null, phase: 'opening', mode: 'auto', model: 'claude-haiku-5', offModel: '', effort: 'low',
    account: 'acc-c', style: 'terse', held: null, error: null, sending: false,
  })
  // A seed moved off a model turned off keeps that model for the picker's hint.
  assert.equal(newSideChatTab('k2', { ...picks, offModel: 'claude-opus-5-5' }).offModel, 'claude-opus-5-5')
  assert.equal(newSideChatTab('s1', picks, side('s1')).phase, 'open')
})

test('each tab has its own mode and picks', () => {
  const a = newSideChatTab('a', picks)
  const b = newSideChatTab('b', picks)
  a.mode = 'acceptEdits'
  a.model = 'claude-opus-5-5'
  assert.equal(b.mode, 'auto')
  assert.equal(picks.mode, 'auto')
  assert.equal(b.model, 'claude-haiku-5')
})

test('add: appended last and selected, with 0, 1 and 10 tabs', () => {
  assert.deepEqual(addSideChatTab([], tab('n')), { tabs: [tab('n')], activeKey: 'n' })
  const one = addSideChatTab([tab('a')], tab('n'))
  assert.deepEqual([keys(one.tabs), one.activeKey], [['a', 'n'], 'n'])
  const many = addSideChatTab(ten, tab('n'))
  assert.equal(many.tabs.length, 11)
  assert.deepEqual([many.tabs[10].key, many.activeKey], ['n', 'n'])
  assert.equal(ten.length, 10, 'the given list is left as it is')
})

test('remove: the active tab hands the selection right, else left; the last one leaves none', () => {
  const abc = [tab('a'), tab('b'), tab('c')]
  assert.deepEqual(removeSideChatTab(abc, 'b', 'b'), { tabs: [tab('a'), tab('c')], activeKey: 'c' })
  assert.deepEqual(removeSideChatTab(abc, 'c', 'c').activeKey, 'b')
  assert.deepEqual(removeSideChatTab(abc, 'a', 'a').activeKey, 'b')
  // Another tab goes: the selection stays.
  assert.deepEqual(removeSideChatTab(abc, 'a', 'c'), { tabs: [tab('b'), tab('c')], activeKey: 'c' })
  assert.deepEqual(removeSideChatTab([tab('a')], 'a', 'a'), { tabs: [], activeKey: null })
  assert.deepEqual(removeSideChatTab(abc, 'zz', 'b'), { tabs: abc, activeKey: 'b' })
  assert.deepEqual(removeSideChatTab([], 'a', null), { tabs: [], activeKey: null })
  const nine = removeSideChatTab(ten, 't9', 't9')
  assert.deepEqual([nine.tabs.length, nine.activeKey], [9, 't8'])
})

test('select: a tab that is there; an unknown key keeps the selection', () => {
  assert.equal(selectSideChatTab(ten, 't3', 't0'), 't3')
  assert.equal(selectSideChatTab(ten, 'gone', 't0'), 't0')
  assert.equal(selectSideChatTab([], 'gone', null), null)
  assert.equal(sideChatActiveTab(ten, 't4'), ten[4])
  assert.equal(sideChatActiveTab(ten, null), null)
  assert.equal(sideChatActiveTab([], 't4'), null)
})

test('title: the first prompt on one line, else the held message; none before either', () => {
  assert.equal(sideChatTabTitle({ side: side('s', '  why is\n\nit   slow? '), held: null }, []), 'why is it slow?')
  assert.equal(sideChatTabTitle({ side: null, held: { prompt: 'held one' } }, []), 'held one')
  assert.equal(sideChatTabTitle({ side: side('s', null), held: { prompt: 'held one' } }, []), 'held one')
  assert.equal(sideChatTabTitle({ side: side('s', null), held: null }, []), null)
  // A prompt of images only has no text to show.
  assert.equal(sideChatTabTitle({ side: side('s', ''), held: null }, []), null)
  // The user's name for the side chat wins over its prompt and a held message, on one line (SE-60).
  const named = { side: side('s', 'why?', { title: '  Login\n bug ' }), held: { prompt: 'held one' } }
  assert.equal(sideChatTabTitle(named, []), 'Login bug')
  assert.equal(sideChatTabTitle({ side: side('s', 'why?', { title: '   ' }), held: null }, []), 'why?')
  assert.equal(sideChatTabTitle({ side: side('s', null, { title: null }), held: null }, []), null)
})

test('a tab has a turn once a prompt went out (even an image only), while it runs, sends or holds one', () => {
  const t = (over) => tab('x', over)
  assert.equal(sideChatTabHasTurn(t({ side: side('s') }), false), false)
  assert.equal(sideChatTabHasTurn(t({ side: side('s', 'q') }), false), true)
  assert.equal(sideChatTabHasTurn(t({ side: side('s', '') }), false), true)
  assert.equal(sideChatTabHasTurn(t({ side: side('s') }), true), true)
  assert.equal(sideChatTabHasTurn(t({ side: side('s'), sending: true }), false), true)
  // A Codex tab whose first message waits for the main turn: the user typed it.
  assert.equal(sideChatTabHasTurn(t({ side: null, phase: 'wait', held: { prompt: 'q', images: [] } }), false), true)
})

test('hiding the panel keeps the tabs with a turn and archives the empty ones', () => {
  const tabs = [
    tab('asked', { side: side('s1', 'q') }),
    tab('empty', { side: side('s2') }),
    tab('held', { side: null, phase: 'wait', held: { prompt: 'q', images: [] } }),
    tab('running', { side: side('s4') }),
    tab('sending', { side: side('s5'), sending: true }),
    tab('opening', { side: null, phase: 'opening' }),
    tab('waiting', { side: null, phase: 'wait' }),
    tab('failed', { side: null, phase: 'error', error: 'x' }),
    tab('empty2', { side: side('s9') }),
    tab('asked2', { side: side('s10', 'and?') }),
  ]
  const running = (t) => t.key === 'running'
  const noDraft = () => false
  const out = sideChatTabsOnHide(tabs, 'asked2', running, noDraft)
  assert.deepEqual(keys(out.tabs), ['asked', 'held', 'running', 'sending', 'asked2'])
  assert.deepEqual(out.archive.map((t) => t.side.id), ['s2', 's9'])
  assert.equal(out.activeKey, 'asked2')
  // The active tab goes: the last one left is selected.
  assert.equal(sideChatTabsOnHide(tabs, 'empty', running, noDraft).activeKey, 'asked2')
  // Nothing has a turn: nothing left, every made fork archived.
  const none = sideChatTabsOnHide([tab('a', { side: side('s1') }), tab('b', { side: null, phase: 'opening' })], 'a', () => false, noDraft)
  assert.deepEqual([none.tabs, none.activeKey, none.archive.map((t) => t.key)], [[], null, ['a']])
  assert.deepEqual(sideChatTabsOnHide([], null, () => false, noDraft), { tabs: [], activeKey: null, archive: [] })
  const tenEmpty = ten.map((t, i) => ({ ...t, side: side(`s${i}`) }))
  assert.equal(sideChatTabsOnHide(tenEmpty, 't0', () => false, noDraft).archive.length, 10)
  // A tab that never ran a turn but holds a typed draft stays (with a fork or still making it); one without goes.
  const typed = [tab('drafted', { side: side('s1') }), tab('forking', { side: null, phase: 'opening' }), tab('blank', { side: side('s2') })]
  const withDraft = sideChatTabsOnHide(typed, 'blank', () => false, (t) => t.key !== 'blank')
  assert.deepEqual(keys(withDraft.tabs), ['drafted', 'forking'])
  assert.deepEqual(withDraft.archive.map((t) => t.key), ['blank'])
  assert.equal(withDraft.activeKey, 'forking')
})

test('"+" waits while a fork is being made or an empty tab waits for the main turn', () => {
  assert.equal(sideChatCanAddTab([]), true)
  assert.equal(sideChatCanAddTab(ten), true)
  assert.equal(sideChatCanAddTab([tab('a'), tab('b', { phase: 'opening' })]), false)
  assert.equal(sideChatCanAddTab([tab('a', { phase: 'wait' })]), false)
  assert.equal(sideChatCanAddTab([tab('a', { phase: 'wait', held: { prompt: 'q', images: [] } })]), true)
  assert.equal(sideChatCanAddTab([tab('a', { phase: 'error' })]), true)
})

test('restored after a restart: one tab per open side chat, oldest first, the newest active', () => {
  assert.deepEqual(sideChatRestoredTabs([], picks), { tabs: [], activeKey: null })
  const one = sideChatRestoredTabs([side('s1', 'q')], picks)
  assert.deepEqual([keys(one.tabs), one.activeKey, one.tabs[0].phase, one.tabs[0].mode], [['s1'], 's1', 'open', 'auto'])
  assert.equal(one.tabs[0].model, 'claude-haiku-5')
  const sides = Array.from({ length: 10 }, (_, i) => side(`s${i}`))
  const many = sideChatRestoredTabs(sides, picks)
  assert.deepEqual(keys(many.tabs), sides.map((s) => s.id))
  assert.equal(many.activeKey, 's9')
})

test('a listed side chat keeps its own account; the other picks come from the main composer', () => {
  const restored = (s) => sideChatRestoredTabs([s], picks).tabs[0]
  const merged = (s) => sideChatMissingTabs([], [s], picks)[0]
  assert.equal(restored(side('s1', null, { claude_account_id: 'acc-b' })).account, 'acc-b')
  assert.equal(restored(side('s2', null, { engine: 'codex', codex_account_id: 'cx-b', claude_account_id: 'acc-x' })).account, 'cx-b')
  // No account of its engine on the side run: the default, never the main composer's.
  assert.equal(restored(side('s3')).account, '')
  assert.equal(restored(side('s4', null, { claude_account_id: '  ' })).account, '')
  assert.equal(restored(side('s5', null, { engine: 'codex', claude_account_id: 'acc-x' })).account, '')
  assert.equal(merged(side('s7', 'moved', { claude_account_id: 'acc-b' })).account, 'acc-b')
  for (const t of [restored(side('s8', null, { claude_account_id: 'acc-b' })), merged(side('s9', null, { claude_account_id: 'acc-b' }))]) {
    assert.deepEqual([t.model, t.effort, t.style, t.mode], ['claude-haiku-5', 'low', 'terse', 'auto'])
  }
})

test('the dock, the tray and notifications skip the side chat of every tab of every session', () => {
  const states = [
    { visible: true, tabs: [tab('a', { side: side('s1') }), tab('b', { side: null, phase: 'opening' }), tab('c', { side: side('s3') })] },
    { visible: false, tabs: [tab('d', { side: side('s4') })] },
    { visible: false, tabs: [] },
  ]
  assert.deepEqual([...sideChatIds(states)], ['s1', 's3', 's4'])
  assert.equal(sideChatIds([]).size, 0)
})

test('a tab without a side chat (opening, waiting, failed) closes without asking; one with a side chat asks, then archives', () => {
  assert.equal(sideChatTrashStep(tab('a', { side: side('s1') })), 'confirm')
  assert.equal(sideChatTrashStep(tab('a', { side: side('s1', 'q') })), 'confirm')
  assert.equal(sideChatTrashStep(tab('b', { side: null, phase: 'opening' })), 'drop')
  assert.equal(sideChatTrashStep(tab('c', { side: null, phase: 'wait', held: { prompt: 'q', images: [] } })), 'drop')
  assert.equal(sideChatTrashStep(tab('d', { side: null, phase: 'error', error: 'no_log' })), 'drop')
})

test('a tab whose archive failed on hide goes back to its old place, not to the end', () => {
  const order = ['a', 'b', 'c', 'd'].map((k) => tab(k))
  const [a, b, c, d] = order
  assert.deepEqual(keys(sideChatTabBack([a, c, d], b, order)), ['a', 'b', 'c', 'd'])
  assert.deepEqual(keys(sideChatTabBack([b, c, d], a, order)), ['a', 'b', 'c', 'd'])
  assert.deepEqual(keys(sideChatTabBack([a, b, c], d, order)), ['a', 'b', 'c', 'd'])
  assert.deepEqual(keys(sideChatTabBack([], b, order)), ['b'])
  // Two failed: each back in turn.
  assert.deepEqual(keys(sideChatTabBack(sideChatTabBack([a, d], b, order), c, order)), ['a', 'b', 'c', 'd'])
  // A tab made meanwhile stays after the old ones.
  assert.deepEqual(keys(sideChatTabBack([a, c, tab('new')], b, order)), ['a', 'b', 'c', 'new'])
})

test('a session merge: the listed side chats no tab shows become new tabs, oldest first', () => {
  const tabs = [tab('s1', { side: side('s1', 'q') }), tab('k', { side: null, phase: 'opening' })]
  const added = sideChatMissingTabs(tabs, [side('s1', 'q'), side('s7', 'moved'), side('s8')], picks)
  assert.deepEqual(keys(added), ['s7', 's8'])
  assert.deepEqual(added.map((t) => [t.side.id, t.phase, t.mode, t.model]), [
    ['s7', 'open', 'auto', 'claude-haiku-5'], ['s8', 'open', 'auto', 'claude-haiku-5'],
  ])
  assert.deepEqual(sideChatMissingTabs(tabs, [side('s1')], picks), [])
  assert.deepEqual(sideChatMissingTabs([], [], picks), [])
})

test('arrow keys move between tabs and wrap around', () => {
  const tabs = ['a', 'b', 'c'].map((k) => tab(k))
  assert.equal(sideChatTabNeighbour(tabs, 'a', 1), 'b')
  assert.equal(sideChatTabNeighbour(tabs, 'c', 1), 'a')
  assert.equal(sideChatTabNeighbour(tabs, 'a', -1), 'c')
  assert.equal(sideChatTabNeighbour(tabs, 'b', -1), 'a')
  assert.equal(sideChatTabNeighbour([tab('a')], 'a', 1), 'a')
  assert.equal(sideChatTabNeighbour(tabs, 'gone', 1), null)
})

test('a hidden panel lists its side chats again only when no fork is being made (it would show twice)', () => {
  assert.equal(sideChatCanRelist([]), true)
  assert.equal(sideChatCanRelist([tab('a'), tab('b', { phase: 'wait', held: 'q' }), tab('c', { phase: 'error' })]), true)
  assert.equal(sideChatCanRelist([tab('a'), tab('b', { phase: 'opening' })]), false)
})

test('each tab has an element id, distinct per key, for the tab panel to name it', () => {
  assert.equal(sideChatTabId('s1'), 'side-chat-tab-s1')
  assert.notEqual(sideChatTabId('s1'), sideChatTabId('s2'))
})

test("a side chat's first turn resumes in the mode the main composer showed when it opened", () => {
  const seed = (modePick, engine = 'claude') => sideChatSeed({
    engine, model: 'claude-haiku-5', effort: 'low', stylePick: '', modePick, defaultMode: 'acceptEdits',
  })
  const firstTurn = (picked) => sideChatResumeArgs(newSideChatTab('k', picked), ['low', 'high'], '', 'q').permissionMode
  assert.equal(firstTurn(seed('')), 'acceptEdits')
  assert.equal(firstTurn(seed('auto')), 'auto')
  assert.equal(firstTurn(seed('auto', 'codex')), 'auto')
})

const SRC = new URL('../../', import.meta.url)
const source = (path) => readFileSync(new URL(path, SRC), 'utf8')
const sourcesUnder = (dir) => readdirSync(new URL(dir, SRC)).flatMap((name) => {
  const path = `${dir}/${name}`
  if (statSync(new URL(path, SRC)).isDirectory()) return name === '__tests__' ? [] : sourcesUnder(path)
  return /\.(ts|vue)$/.test(name) ? [path] : []
})

test("the side chat picker stars the main composer's default mode and writes only its tab's mode", () => {
  const picker = source('components/sessions/useSideChatPicker.ts')
  assert.match(picker, /markDefault\(permissionModeOptions\(t\), sessionDefaults\.value\.permissionMode\)/)
  assert.doesNotMatch(picker, /permissionMode\.value\s*=/)
  const picksNow = source('components/sessions/useSideChat.ts').match(/function picksNow\(\)[\s\S]*?\n {2}\}\n/)?.[0] ?? ''
  assert.match(picksNow, /modePick: permissionMode\.value/)
  assert.match(picksNow, /defaultMode: sessionDefaults\.value\.permissionMode/)
  for (const path of ['lib', 'components', 'stores'].flatMap(sourcesUnder)) {
    assert.doesNotMatch(source(path), /SIDE_CHAT_DEFAULT_MODE/, path)
  }
})
