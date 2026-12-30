// Unit tests for lib/sideChatWindow.ts (SE-41: the side chat in its own window),
// plus source checks of the parts that wire it (no Vue / Tauri harness here).
// Run: node --test src/lib/__tests__/sideChatWindow.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  HANDOFF_WAIT_MS, SIDE_CHAT_WINDOW_EVENTS, acceptRoster, hostDockFallback, hostEntry, hostOnAck, hostOnForward, hostOnReady, parseAction, parseDock,
  parseHandoff, parseReady, parseReference, parseReferenceDone, parseRoster, parseRosterRequest, parseSideIds, requestReply,
  sideChatBundle, sideChatCanMove, sideChatDraftsToApply, sideChatFromBundle, sideChatRoster, windowArrival,
} from '../sideChatWindow.ts'

const side = (id, over = {}) => ({
  id, main_run_id: 'main', project_id: 'p', engine: 'codex', status: 'done', session_id: null, title: null, from: 7,
  conversation: true, prompt: 'why?', claude_account_id: null, codex_account_id: 'acc', ...over,
})
const tab = (key, over = {}) => ({
  key, side: side(key), phase: 'open', mode: 'plan', model: 'gpt-5', offModel: 'gpt-4', effort: 'high', account: 'acc',
  style: 'brief', held: null, error: null, sending: false, ...over,
})
const draft = (text, over = {}) => ({ text, images: [], files: [], ...over })
const keysOf = (t) => [`side-chat:${t.side?.id ?? t.key}`, `side-chat:${t.key}`]

function bundleOf(st, drafts = {}, running = () => false, extra = {}) {
  return sideChatBundle(st, { draftKeys: keysOf, draftOf: (k) => drafts[k] ?? null, running, ...extra })
}

test('a bundle keeps tab order, the active tab, every pick and mode, held messages and both draft keys', () => {
  const held = { prompt: 'later', images: [{ media_type: 'image/png', data: 'AAA' }], quotes: { set: 'q', items: [] } }
  const st = {
    tabs: [tab('a'), tab('w', { side: side('w', { engine: 'codex' }), phase: 'wait', held })],
    activeKey: 'w', focusSeq: 9, visible: true,
  }
  const drafts = {
    'side-chat:a': draft('typed', { images: [{ media_type: 'image/png', data: 'BBB' }], quotes: [{ id: 'q1', excerpt: 'x' }] }),
    'side-chat:w': draft('w'),
  }
  const b = bundleOf(st, drafts)
  assert.deepEqual(b.tabs.map((t) => t.key), ['a', 'w'])
  assert.equal(b.activeKey, 'w')
  for (const k of ['mode', 'model', 'offModel', 'effort', 'account', 'style']) assert.equal(b.tabs[0][k], st.tabs[0][k], k)
  assert.deepEqual(b.tabs[1].held, held)
  assert.deepEqual(b.drafts, drafts)
  // Plain data: the state it came from may change on.
  st.tabs[0].model = 'changed'
  assert.equal(b.tabs[0].model, 'gpt-5')
})

test('a bundle leaves opening tabs out, moves the active key, resets sending and lists running side chats', () => {
  const st = {
    tabs: [tab('a', { sending: true }), tab('b'), { ...tab('o'), side: null, phase: 'opening' }],
    activeKey: 'o', focusSeq: 1, visible: true,
  }
  const b = bundleOf(st, { 'side-chat:o': draft('lost?') }, (t) => t.key === 'b')
  assert.deepEqual(b.tabs.map((t) => t.key), ['a', 'b'])
  assert.equal(b.activeKey, 'b')
  assert.equal(b.tabs[0].sending, false)
  assert.deepEqual(b.running, ['b'])
  assert.deepEqual(b.drafts, {}, 'drafts only for tabs that move')
  assert.equal(bundleOf({ tabs: [], activeKey: null, focusSeq: 0, visible: true }).activeKey, null)
})

test('a bundle round-trips into the same panel and honours visible', () => {
  const st = { tabs: [tab('a'), tab('b')], activeKey: 'a', focusSeq: 5, visible: true }
  const back = sideChatFromBundle(bundleOf(st))
  assert.deepEqual({ ...back, focusSeq: 0 }, { ...st, focusSeq: 0 })
  assert.equal(back.focusSeq, 1)
  assert.equal(sideChatFromBundle(bundleOf(st, {}, () => false, { visible: false })).visible, false)
})

test('the panel moves only with no tab opening or sending; a waiting tab with a held message moves', () => {
  assert.equal(sideChatCanMove([tab('a'), tab('b', { phase: 'opening' })]), false)
  assert.equal(sideChatCanMove([tab('a', { sending: true })]), false)
  assert.equal(sideChatCanMove([tab('a', { phase: 'wait', held: { prompt: 'x' } }), tab('b')]), true)
  assert.equal(sideChatCanMove([]), true)
})

test('the roster carries only ids, titles and what is shown', () => {
  const st = { tabs: [tab('a'), { ...tab('o'), side: null, phase: 'opening' }], activeKey: 'a', focusSeq: 2, visible: true }
  assert.deepEqual(sideChatRoster(st, true), {
    tabs: [{ key: 'a', side: { id: 'a', from: 7, prompt: 'why?', title: null } }, { key: 'o', side: null }],
    activeKey: 'a', visible: true, focused: true,
  })
  // A named side chat's name goes with it: the main window's references title it so (SE-60).
  const named = sideChatRoster({ tabs: [tab('n', { side: side('n', { title: 'Login bug' }) })], activeKey: 'n', visible: true }, false)
  assert.deepEqual(named.tabs, [{ key: 'n', side: { id: 'n', from: 7, prompt: 'why?', title: 'Login bug' } }])
  assert.equal(parseRoster({ mainRunId: 'm', label: 'l', panel: named }).panel.tabs[0].side.title, 'Login bug')
  assert.deepEqual(sideChatRoster(null, false), { tabs: [], activeKey: null, visible: false, focused: false })
})

test('the host sends the frozen bundle once, queues actions until the window holds the panel', () => {
  const b = bundleOf({ tabs: [tab('a')], activeKey: 'a', focusSeq: 1, visible: true })
  const ask = { kind: 'ask', text: 'what is X' }
  // Asked before the window was ready: rides with the hand-off.
  let e = hostOnForward(hostEntry('session-sidechat-1', b), ask)
  assert.equal(e.send, false)
  const first = hostOnReady(e.entry, 'session-sidechat-1')
  assert.deepEqual(first.reply, { bundle: b, actions: [ask] })
  // Asked after the hand-off went out, before the ack: flushed on the ack.
  const reveal = { kind: 'reveal', sideRunId: 'a' }
  e = hostOnForward(first.entry, reveal)
  assert.equal(e.send, false)
  const acked = hostOnAck(e.entry)
  assert.deepEqual(acked.flush, [reveal])
  assert.equal(hostOnForward(acked.entry, ask).send, true)
  // The window reloaded: no bundle again, it lists from the backend.
  const again = hostOnReady(acked.entry, 'session-sidechat-1')
  assert.equal(again.reply.bundle, null)
  assert.equal(again.entry.acked, false)
  // A window this main window never opened (it reloaded): no bundle either.
  assert.deepEqual(hostOnReady(undefined, 'session-sidechat-1').reply, { bundle: null, actions: [] })
})

test('a window gone before it took the panel gives back what the main window froze, and what was asked meanwhile', () => {
  const b = bundleOf({ tabs: [tab('a', { phase: 'wait', held: { prompt: 'h', images: [] } })], activeKey: 'a', focusSeq: 1, visible: true })
  const ask = { kind: 'ask', text: 'what is X', id: 'a1' }
  const reveal = { kind: 'reveal', sideRunId: 'a', id: 'a2' }
  // Crashed (no dock, `ran` unknown) before its first ready: the frozen bundle and the queue.
  const before = hostOnForward(hostEntry('w', b), ask).entry
  assert.deepEqual(hostDockFallback(before, null, null), { bundle: b, actions: [ask] })
  // After the hand-off went out, before the ack: what was handed and what queued since.
  const handed = hostOnForward(hostOnReady(before, 'w').entry, reveal).entry
  assert.deepEqual(hostDockFallback(handed, null, null), { bundle: b, actions: [ask, reveal] })
  // The window held it (acked) and crashed: nothing to fall back to, its actions are taken as run.
  const acked = hostOnAck(handed).entry
  assert.deepEqual(hostDockFallback(acked, null, null), { bundle: null, actions: [] })
  assert.deepEqual(hostDockFallback(undefined, null, null), { bundle: null, actions: [] })
  // A reload's second ready gets nothing, and nothing frozen is kept for it.
  assert.deepEqual(hostDockFallback(hostOnReady(hostOnAck(handed).entry, 'w').entry, null, null), { bundle: null, actions: [] })
})

test('a dock gives back every action the window received but did not run, once', () => {
  const b = bundleOf({ tabs: [tab('a')], activeKey: 'a', focusSeq: 1, visible: true })
  const own = bundleOf({ tabs: [tab('z')], activeKey: 'z', focusSeq: 1, visible: false })
  const ask = { kind: 'ask', text: 'first', id: 'a1' }
  const late = { kind: 'ask', text: 'sent while it closes', id: 'a3' }
  const reveal = { kind: 'reveal', sideRunId: 'a', id: 'a2' }
  // Handed with the hand-off, flushed at the ack, sent after it: every one is on the book.
  let e = hostOnReady(hostOnForward(hostEntry('w', b), ask).entry, 'w').entry
  e = hostOnForward(e, reveal).entry
  e = hostOnAck(e).entry
  const after = hostOnForward(e, late)
  assert.equal(after.send, true)
  e = after.entry
  // The window ran the first two, then started closing: only the late one comes back.
  assert.deepEqual(hostDockFallback(e, own, ['a1', 'a2']), { bundle: own, actions: [late] })
  // Closed while waiting (ran nothing, no bundle of its own): the frozen bundle and all of it.
  const waiting = hostOnForward(hostOnReady(hostOnForward(hostEntry('w', b), ask).entry, 'w').entry, reveal).entry
  assert.deepEqual(hostDockFallback(waiting, null, []), { bundle: b, actions: [ask, reveal] })
  // Ran everything: nothing to replay.
  assert.deepEqual(hostDockFallback(e, own, ['a1', 'a2', 'a3']), { bundle: own, actions: [] })
  assert.deepEqual(parseDock({ requestId: 'r', mainRunId: 'm', bundle: null, ran: ['a1', 2, ''] }), {
    requestId: 'r', mainRunId: 'm', bundle: null, ran: ['a1'],
  })
  assert.deepEqual(parseAction({ to: 'me', mainRunId: 'm', action: { kind: 'ask', text: 'x', id: 'i' } }, 'me')?.action, { kind: 'ask', text: 'x', id: 'i' })
  // The id is the exactly-once key: one that is not a non-empty string makes the action malformed.
  assert.equal(parseAction({ to: 'me', mainRunId: 'm', action: { kind: 'ask', text: 'x', id: 7 } }, 'me'), null)
  assert.equal(parseAction({ to: 'me', mainRunId: 'm', action: { kind: 'reveal', sideRunId: 's', id: '' } }, 'me'), null)
})

test('a request whose emit fails rejects and stops listening', async () => {
  const bus = fakeBus()
  bus.emit = async () => { throw new Error('too large') }
  await assert.rejects(requestReply(bus, { event: 'ask', payload: {} }, 'done', 'r3', 1000), /too large/)
  assert.equal(bus.count('done'), 0)
})

test('the window applies a bundle, restores without one or on timeout, ignores a late one', () => {
  const b = bundleOf({ tabs: [], activeKey: null, focusSeq: 0, visible: true })
  assert.equal(windowArrival('waiting', b), 'apply')
  assert.equal(windowArrival('waiting', null), 'restore')
  assert.equal(windowArrival('waiting', 'timeout'), 'restore')
  assert.equal(windowArrival('restored', b), 'ignore')
  assert.equal(windowArrival('applied', 'timeout'), 'ignore')
  // Closing already (the main window took back what it froze, actions included): a late hand-off runs nothing.
  assert.equal(windowArrival('waiting', b, true), 'drop')
  assert.equal(windowArrival('waiting', 'timeout', true), 'drop')
  assert.equal(windowArrival('restored', b, true), 'drop')
  assert.equal(windowArrival('waiting', b, false), 'apply')
  assert.ok(HANDOFF_WAIT_MS <= 5000)
})

function fakeBus() {
  const handlers = new Map()
  const sent = []
  return {
    sent,
    fire: (event, payload) => (handlers.get(event) ?? []).forEach((h) => h(payload)),
    emit: async (event, payload) => { sent.push([event, payload]) },
    listen: async (event, h) => {
      handlers.set(event, [...(handlers.get(event) ?? []), h])
      return () => handlers.set(event, handlers.get(event).filter((x) => x !== h))
    },
    count: (event) => (handlers.get(event) ?? []).length,
  }
}

test('a request resolves on its own reply only, and times out without one', async () => {
  const bus = fakeBus()
  const asked = requestReply(bus, { event: 'ask', payload: { a: 1 } }, 'done', 'r1', 1000)
  await new Promise((r) => setTimeout(r, 0))
  assert.deepEqual(bus.sent, [['ask', { a: 1, requestId: 'r1' }]])
  bus.fire('done', { requestId: 'other', result: 'x' })
  bus.fire('done', { requestId: 'r1', result: 'added' })
  assert.deepEqual(await asked, { requestId: 'r1', result: 'added' })
  assert.equal(bus.count('done'), 0, 'unlistened')
  assert.equal(await requestReply(fakeBus(), { event: 'ask', payload: {} }, 'done', 'r2', 5), 'timeout')
})

test('only drafts that differ are written', () => {
  const have = { 'side-chat:a': draft('same'), 'side-chat:b': draft('old') }
  const current = (k) => have[k] ?? draft('')
  const img = draft('', { images: [{ media_type: 'image/png', data: 'CCC' }] })
  assert.deepEqual(sideChatDraftsToApply({ 'side-chat:a': draft('same'), 'side-chat:b': draft('new'), 'side-chat:c': img }, current), [
    ['side-chat:b', draft('new')], ['side-chat:c', img],
  ])
})

test('every event is parsed with a guard: malformed or for another window is ignored', () => {
  const b = bundleOf({ tabs: [tab('a')], activeKey: 'a', focusSeq: 1, visible: true })
  assert.deepEqual(parseReady({ mainRunId: 'm', label: 'l' }), { mainRunId: 'm', label: 'l' })
  assert.equal(parseReady({ mainRunId: 'm' }), null)
  assert.deepEqual(parseHandoff({ to: 'me', mainRunId: 'm', bundle: b, actions: [{ kind: 'ask', text: 'x' }, { kind: 'bad' }] }, 'me'), {
    mainRunId: 'm', bundle: b, actions: [{ kind: 'ask', text: 'x' }],
  })
  assert.equal(parseHandoff({ to: 'other', mainRunId: 'm', bundle: null }, 'me'), null)
  assert.equal(parseHandoff({ to: 'me', mainRunId: 'm', bundle: { tabs: 'x' } }, 'me'), null)
  assert.deepEqual(parseHandoff({ to: 'me', mainRunId: 'm', bundle: null }, 'me'), { mainRunId: 'm', bundle: null, actions: [] })
  assert.deepEqual(parseAction({ to: 'me', mainRunId: 'm', action: { kind: 'reveal', sideRunId: 's' } }, 'me'), {
    mainRunId: 'm', action: { kind: 'reveal', sideRunId: 's' },
  })
  assert.equal(parseAction({ to: 'me', mainRunId: 'm', action: { kind: 'draft', quote: {} } }, 'me'), null)
  assert.equal(parseAction({ to: 'x', mainRunId: 'm', action: { kind: 'ask', text: '' } }, 'me'), null)
  const panel = sideChatRoster({ tabs: [tab('a')], activeKey: 'a', visible: true }, false)
  assert.deepEqual(parseRoster({ mainRunId: 'm', label: 'l', panel }), { mainRunId: 'm', label: 'l', panel, reply: false })
  assert.equal(parseRoster({ mainRunId: 'm', label: 'l', panel: { tabs: [{ key: 1 }] } }), null)
  const { activeKey: _drop, ...noActive } = panel
  assert.equal(parseRoster({ mainRunId: 'm', label: 'l', panel: noActive }), null)
  assert.equal(parseRoster({ mainRunId: 'm', label: 'l', panel: { ...panel, activeKey: 3 } }), null)
  assert.deepEqual(parseRosterRequest({}), { mainRunId: null })
  assert.equal(parseRosterRequest(null), null)
  assert.deepEqual(parseDock({ requestId: 'r', mainRunId: 'm', bundle: null }), { requestId: 'r', mainRunId: 'm', bundle: null, ran: [] })
  assert.equal(parseDock({ requestId: 'r', mainRunId: 'm' }), null)
  assert.equal(parseSideIds({ mainRunId: 'm', sideRunId: 's' }), null)
  const ref = { requestId: 'r', mainRunId: 'm', sideRunId: 's', from: 'win', writer: 'main' }
  assert.deepEqual(parseReference(ref, 'main'), { requestId: 'r', mainRunId: 'm', sideRunId: 's', from: 'win' })
  assert.equal(parseReference(ref, 'session-x'), null)
  assert.deepEqual(parseReferenceDone({ requestId: 'r', to: 'win', result: 'already' }, 'win'), { requestId: 'r', result: 'already' })
  assert.equal(parseReferenceDone({ requestId: 'r', to: 'win', result: 'nope' }, 'win'), null)
  assert.equal(parseReferenceDone({ requestId: 'r', to: 'other', result: 'added' }, 'win'), null)
  assert.ok(Object.values(SIDE_CHAT_WINDOW_EVENTS).every((e) => e.startsWith('side-chat-window:')))
})

test('a roster is mirrored while away, or as the answer to a roster request', () => {
  assert.equal(acceptRoster(true, false), true)
  assert.equal(acceptRoster(false, true), true)
  assert.equal(acceptRoster(false, false), false)
})

const SRC = new URL('../../', import.meta.url).pathname
const read = (file) => readFileSync(SRC + file, 'utf8')

test('the side chat window is a session window with its own flag, label and size', () => {
  assert.match(read('lib/windowMode.ts'), /export const IS_SIDE_CHAT_WINDOW = IS_SESSION_WINDOW && params\.get\('sideChatWindow'\) === '1'/)
  const win = read('lib/sessionWindow.ts')
  assert.match(win, /hashLabel\(runId, 'session-sidechat-'\)/)
  assert.match(win, /sideChatWindow: '1'/)
  assert.match(win, /width: 420, height: 720, minWidth: 320, minHeight: 400/)
  const caps = JSON.parse(readFileSync(new URL('../../../src-tauri/capabilities/default.json', import.meta.url), 'utf8'))
  assert.ok(caps.windows.includes('session-*'), 'the session-* capability covers the label')
  assert.match(read('App.vue'), /IS_SIDE_CHAT_WINDOW \? t\('run\.sideChat\.windowTitle', \{ name \}\)/)
})

test('RunView renders only the side chat panel in its window, before the agents branch', () => {
  const view = read('views/RunView.vue')
  const own = view.indexOf('<div v-if="IS_SIDE_CHAT_WINDOW" class="flex h-full overflow-hidden"><SideChatPanel fill /></div>')
  assert.notEqual(own, -1)
  assert.ok(own < view.indexOf(`v-else-if="agentsPlace === 'window'"`))
  // A session pop-out still has none.
  assert.match(view, /<SideChatPanel v-if="!isSessionWindow" \/>/)
  assert.match(read('components/sessions/SideChatPanel.vue'), /fill \? 'w-full flex-1' : 'relative shrink-0 border-l'/)
})

test('the header moves the panel out and back, disabled while a tab opens or sends', () => {
  const tabs = read('components/sessions/SideChatTabs.vue')
  assert.match(tabs, /t\('run\.sideChat\.openWindow'\)/)
  assert.match(tabs, /t\('run\.dockToMain'\)/)
  assert.match(tabs, /:disabled="!canMove"/)
  assert.match(tabs, /SquareArrowOutUpRight/)
  assert.match(tabs, /SquareArrowDownLeft/)
})

test('the panel routes to its window while away and keeps away drafts from the sweep', () => {
  const chat = read('components/sessions/useSideChat.ts')
  assert.match(chat, /\[\.\.\.store\.byMain\.values\(\), \.\.\.store\.away\.values\(\)\]/)
  assert.match(chat, /win\.quoteToMain\(id, /)
  assert.match(chat, /win\.referenceToMain\(id, s\.id\)/)
  assert.match(chat, /sideChatAskBlock\(currentRun\.value, isSessionWindow && !win\.inWindow\)/)
  assert.match(chat, /kind: 'ask', text/)
  assert.match(chat, /kind: 'draft', quote: q/)
  const refs = read('components/sessions/useSideChatRefs.ts')
  assert.match(refs, /store\.byMain\.get\(id\)\?\.tabs \?\? store\.away\.get\(id\)\?\.tabs \?\? \[\]/)
  assert.match(read('components/sessions/useComposerSessionMention.ts'), /openSideChatRefAnywhere\(mainRunId, m\.id, projectId\.value\)/)
})

test('cross-window quotes, close purposes, notices and the host are wired', () => {
  const quote = read('lib/quoteAppend.ts')
  assert.match(quote, /export const DRAFT_QUOTE_APPEND = 'quote:append-draft'/)
  assert.match(quote, /listen<DraftQuoteAppend>\(DRAFT_QUOTE_APPEND, \(\{ payload: q \}\) => \{\s*if \(q\?\.writer !== me/)
  assert.match(read('lib/windowClose.ts'), /guard: \(raise: \(\) => Promise<void>, purpose: LeavePurpose\) => Promise<boolean>/)
  assert.match(read('main.ts'), /void installSideChatWindowEvents\(\)/)
  assert.match(read('components/PermissionNotifier.vue'), /shownElsewhere: !!main && sideChats\.showingAway\(main, s\.runId\)/)
  const store = read('stores/sideChats.ts')
  assert.match(store, /sideChatPanels\(away\)/)
  assert.match(store, /sideChatIds\(away\.values\(\)\)/)
})

test('the window settles a session only while it is still on screen, and survives failed moves', () => {
  const chat = read('components/sessions/useSideChat.ts')
  // A switch during the label lookup: the held loop reads the session on screen, so it stops.
  assert.match(chat, /await win\.recheck\(id\) \|\| currentRunId\.value !== id\) return/)
  const host = read('lib/sideChatWindowHost.ts')
  // A window that could not open is a window that did not: the panel stays here.
  assert.match(host, /win = await openSideChatWindow\(projectId, mainRunId\)\.catch\(/)
  // A dock that could not be sent still lets the window close.
  assert.match(host, /export async function handBackSideChat[\s\S]*?try \{[\s\S]*?\} catch \(e\) \{[\s\S]*?return false/)
  const win = read('components/sessions/useSideChatWindow.ts')
  assert.match(win, /await handBack\(\)\.catch\(/)
  // While it closes the window runs no forwarded action; the dock says which ones it ran.
  assert.match(win, /if \(docking\) return\s*if \(a\.id\) ran\.add\(a\.id\)\s*return runAction\(mainRunId, a\)/)
  assert.match(win, /handBackSideChat\(mainRunId, bundle, \[\.\.\.ran\]\)/)
  assert.match(host, /takeBack\(p\.mainRunId, p\.bundle, p\.ran\)/)
  assert.match(host, /const back = hostDockFallback\(entries\.get\(mainRunId\), bundle, ran\)/)
  assert.match(host, /const a = \{ \.\.\.action, id: action\.id \?\? crypto\.randomUUID\(\) \}/)
  // A hand-off arriving while the window closes: dropped before any of its actions run.
  assert.match(win, /const step = windowArrival\(arrival, got, docking\)\s*if \(step === 'drop'\) return\s*for \(const a of actions\) act\(a\)/)
  // The main window replays what a window closed before the hand-off never ran, one at a time, on that session only.
  assert.match(win, /if \(!IS_SESSION_WINDOW\) \{\s*watch\(\(\) => \{/)
  assert.match(win, /return id && store\.returned\.get\(id\)\?\.actions\.length \? id : null/)
  assert.match(win, /while \(id && back\?\.actions\.length && currentRunId\.value === id\) \{\s*const a = back\.actions\.shift\(\)!\s*await runAction\(id, a\)/)
})
