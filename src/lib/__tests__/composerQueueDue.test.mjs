// A turn that ends while its session is not on screen: the main window marks
// the queue due, and the composer that owns the queue sends the first message
// once, when it shows the run again. A failed turn end sends nothing and holds;
// a run not shown, a turn running or another window owning the queue waits.
// The window that does not send the queue also cannot edit a chip (UX-210).
// Loads the real useComposerQueue and queue store, imports rewritten to
// absolute paths or stubs, Tauri's invoke stubbed.
// Run: node --test src/lib/__tests__/composerQueueDue.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const f = (p) => pathToFileURL(p).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'composer-queue-due-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const pinia = u('node_modules/pinia/dist/pinia.mjs')
const vue = u('node_modules/vue/index.mjs')
const write = (name, src) => { const p = path.join(tmp, name); fs.writeFileSync(p, src); return p }

const storeFile = write('messageQueue.ts', fs.readFileSync(path.join(root, 'src/stores/messageQueue.ts'), 'utf8')
  .replace("'@/lib/messageQueue'", `'${u('src/lib/messageQueue.ts')}'`)
  .replace("'@/lib/messageQueueStorage'", `'${u('src/lib/messageQueueStorage.ts')}'`)
  .replace(/^import type .*$/gm, '')
  .replace("from 'pinia'", `from '${pinia}'`)
  .replace("from 'vue'", `from '${vue}'`))
const tauriStub = write('tauri.mjs', 'export const invoke = (...a) => globalThis.__invoke(...a)')
// This window is `main`; `__owner` names the window that takes the run's composer state
// (an Error: the lookup throws; a function: asked each time). A found window keeps its
// `tauri://destroyed` handler in `__destroyed`; `listen` keeps handlers in `__listeners`.
const webviewStub = write('webview.mjs', `export function getCurrentWebviewWindow() { return { label: 'main' } }
export const WebviewWindow = { getByLabel: async (label) => ({ label, once: async (ev, cb) => { if (ev === 'tauri://destroyed') globalThis.__destroyed.set(label, cb); return () => {} } }) }`)
const quoteStub = write('quoteAppend.mjs', `export async function composerWindowLabel() {
  const o = globalThis.__owner
  if (o instanceof Error) throw o
  return typeof o === 'function' ? o() : o
}`)
const eventStub = write('event.mjs', 'export async function listen(name, cb) { (globalThis.__listeners[name] ??= []).push(cb); return () => {} }')
const bgStub = write('backgroundTasks.mjs', 'export function turnJustEnded() { return false }')
const senderFile = write('useQueueSender.ts', fs.readFileSync(path.join(root, 'src/components/sessions/useQueueSender.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from 'vue'", `from '${vue}'`)
  .replace("from '@tauri-apps/api/event'", `from '${f(eventStub)}'`)
  .replace("from '@tauri-apps/api/webviewWindow'", `from '${f(webviewStub)}'`)
  .replace("from '@/lib/quoteAppend'", `from '${f(quoteStub)}'`)
  .replace("from '@/lib/windowsOverlay'", `from '${u('src/lib/windowsOverlay.ts')}'`))
const composerFile = write('useComposerQueue.ts', fs.readFileSync(path.join(root, 'src/components/sessions/useComposerQueue.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from 'vue'", `from '${vue}'`)
  .replace("from '@tauri-apps/api/webviewWindow'", `from '${f(webviewStub)}'`)
  .replace("from '@/lib/tauri'", `from '${f(tauriStub)}'`)
  .replace("from '@/lib/quoteAppend'", `from '${f(quoteStub)}'`)
  .replace("from './useQueueSender'", `from '${f(senderFile)}'`)
  .replace("from '@/lib/messageQueue'", `from '${u('src/lib/messageQueue.ts')}'`)
  .replace("from '@/lib/steerReturn'", `from '${u('src/lib/steerReturn.ts')}'`)
  .replace("from '@/lib/steerPicks'", `from '${u('src/lib/steerPicks.ts')}'`)
  .replace("from '@/lib/backgroundTasks'", `from '${f(bgStub)}'`)
  .replace("from '@/lib/slashCommand'", `from '${u('src/lib/slashCommand.ts')}'`)
  .replace("from '@/lib/limitResume'", `from '${u('src/lib/limitResume.ts')}'`)
  .replace("from '@/stores/messageQueue'", `from '${f(storeFile)}'`))

const stored = new Map()
globalThis.localStorage = { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => { stored.set(k, v) } }
globalThis.window = { addEventListener: () => {} }
globalThis.__invoke = async (cmd) => { throw new Error(`unexpected ${cmd}`) }

const { createPinia, setActivePinia } = await import(pinia)
const { ref, computed } = await import(vue)
const { useMessageQueueStore } = await import(f(storeFile))

const settle = () => new Promise((r) => setTimeout(r, 30))
// A tracked window opened or closed (lib/tray WINDOWS_CHANGED), or the found sending window closed.
const windowsChanged = async () => { for (const cb of globalThis.__listeners['windows:changed'] ?? []) cb(); await settle() }
const closeWindow = async (label) => { globalThis.__destroyed.get(label)(); await settle() }

let n = 0
/**
 * A composer of this window showing `shown`, with run-1's queue holding
 * `queued`. `stored` is left as is when `keepStorage` (a reload: the queue was
 * written before this window started); `newLaunch` is an app restart instead.
 */
async function setup({ shown = 'run-1', queued = ['first', 'second'], owner = 'main', budgetOver = false, keepStorage = false, newLaunch = false, engine = 'claude', picks = null, nowPicks = null, mirrored = false } = {}) {
  if (!keepStorage) stored.clear()
  globalThis.__owner = owner
  // Earlier composers stay alive here: they must not hear this one's window events.
  globalThis.__listeners = {}
  globalThis.__destroyed = new Map()
  setActivePinia(createPinia())
  const store = useMessageQueueStore()
  // The main window's setup, before any composer mounts (useMainWindowEvents).
  if (newLaunch) store.clearDueMarks()
  for (const text of queued) store.enqueue('run-1', { text, images: [], files: [] }, picks)
  const { useComposerQueue } = await import(`${f(composerFile)}?${n++}`)
  const sent = []
  const sentPicks = []
  const toasts = []
  const errors = []
  let done = () => {}
  const busy = ref(false)
  const currentRunId = ref(shown)
  const core = {
    t: (k) => k,
    toast: { error: (text) => { errors.push(text) }, info: (text) => { toasts.push(text) } },
    live: { onAnyDone: (cb) => { done = cb; return () => {} } },
    currentRunId, currentRun: ref({ engine, mirrored }), loadedRunEngine: ref(''),
    effectiveEngine: ref(engine), session: ref(null), runLabel: () => 'Session one',
    runsStore: { refreshMeta: async () => {} }, projectId: ref('p1'),
  }
  const deps = {
    turnBusy: computed(() => busy.value), sendingFollowUp: ref(false), editingMessage: computed(() => null),
    mentionOpen: ref(false), slashOpen: ref(false), followUpInput: ref(''), pendingImages: ref([]),
    pendingFiles: ref([]), draftQuotes: ref([]),
    sendMessage: async (id, take, _steer, sentWith) => { sent.push([id, take().text]); sentPicks.push(sentWith); return 'sent' },
    budgetIsOver: async () => budgetOver, showQuotaNotice: async () => false, focusComposer: () => {},
    queuePicks: () => nowPicks, openForSlash: () => true, askFromSlash: () => {},
  }
  const q = useComposerQueue(core, deps)
  // The run's turn ends: every window hears `run:done`, the main window marks the queue.
  const turnEnd = async (status = 'done') => {
    done('run-1', 'p', status)
    store.markTurnEnd('run-1', status)
    await settle()
  }
  await settle()
  return { q, store, sent, sentPicks, busy, currentRunId, turnEnd, deps, toasts, errors }
}

// Codex has no /init or /clear: a queued one would reach its model as text.
test('a /init queued on a Codex run is refused with a notice and stays in the composer', async () => {
  const { q, store, deps, toasts } = await setup({ engine: 'codex', queued: [] })
  deps.followUpInput.value = '/init'
  q.handleQueue()
  await settle()
  assert.deepEqual(store.get('run-1').items, [])
  assert.equal(deps.followUpInput.value, '/init')
  assert.deepEqual(toasts, ['run.codexSlashUnsupported'])
  deps.followUpInput.value = '/compact'
  q.handleQueue()
  await settle()
  assert.deepEqual(store.get('run-1').items.map((i) => i.draft.text), ['/compact'])
})

// A session synced from the CLI is never written to: a prompt there goes to a fork.
test('nothing is queued on a session synced from the CLI; the draft stays', async () => {
  const { q, store, deps } = await setup({ mirrored: true, queued: [] })
  deps.followUpInput.value = 'later'
  assert.equal(q.handleQueue(), undefined)
  await settle()
  assert.deepEqual(store.get('run-1').items, [])
  assert.equal(deps.followUpInput.value, 'later')
})

test('a /init queued on a Claude run is queued as before', async () => {
  const { q, store, deps, toasts } = await setup({ queued: [] })
  deps.followUpInput.value = '/init'
  q.handleQueue()
  await settle()
  assert.deepEqual(store.get('run-1').items.map((i) => i.draft.text), ['/init'])
  assert.equal(deps.followUpInput.value, '')
  assert.deepEqual(toasts, [])
})

test('a turn that ended while another session was shown sends once when its session is shown again', async () => {
  const { store, sent, currentRunId, turnEnd } = await setup({ shown: 'run-2' })
  await turnEnd()
  assert.deepEqual(sent, [], 'nothing is sent while the run is off screen')
  currentRunId.value = 'run-1'
  await settle()
  assert.deepEqual(sent, [['run-1', 'first']])
  currentRunId.value = 'run-2'
  await settle()
  currentRunId.value = 'run-1'
  await settle()
  assert.deepEqual(sent, [['run-1', 'first']], 'not sent again on a second visit')
  assert.deepEqual(store.get('run-1').items.map((i) => i.draft.text), ['second'])
})

test('a turn that ends on screen still sends right away', async () => {
  const { sent, busy, turnEnd } = await setup()
  busy.value = true
  await settle()
  busy.value = false
  await turnEnd()
  assert.deepEqual(sent, [['run-1', 'first']])
})

test('a failed or cancelled turn end off screen sends nothing on return and shows its hold', async () => {
  for (const status of ['failed', 'cancelled']) {
    const { q, sent, currentRunId, turnEnd } = await setup({ shown: 'run-2' })
    await turnEnd(status)
    currentRunId.value = 'run-1'
    await settle()
    assert.deepEqual(sent, [], status)
    assert.equal(q.queueNotice.value, status === 'failed' ? 'run.queueHeldFailed' : 'run.queueHeldCancelled')
  }
})

test('over budget on return: nothing is sent and the queue is held for the budget', async () => {
  const { q, sent, currentRunId, turnEnd } = await setup({ shown: 'run-2', budgetOver: true })
  await turnEnd()
  currentRunId.value = 'run-1'
  await settle()
  assert.deepEqual(sent, [])
  assert.equal(q.queueNotice.value, 'run.queueHeldBudget')
})

test('a turn running when the session is shown again: the message waits for it', async () => {
  const { sent, busy, currentRunId, turnEnd } = await setup({ shown: 'run-2' })
  await turnEnd()
  busy.value = true // e.g. a message sent from the phone started a turn
  currentRunId.value = 'run-1'
  await settle()
  assert.deepEqual(sent, [])
  busy.value = false
  await settle()
  assert.deepEqual(sent, [['run-1', 'first']])
})

test('a window that does not own the queue never sends from it', async () => {
  const { store, sent, turnEnd } = await setup({ owner: 'session-run-1' })
  await turnEnd()
  assert.deepEqual(sent, [])
  assert.equal(store.get('run-1').due, true, 'the mark stays for the owning window')
})

test('after a reload the marked session sends when shown; an unmarked one sends nothing', async () => {
  const before = await setup({ shown: 'run-2' })
  await before.turnEnd()
  const shownAfterReload = await setup({ queued: [], keepStorage: true })
  assert.deepEqual(shownAfterReload.sent, [['run-1', 'first']])
  const unmarked = await setup()
  assert.deepEqual(unmarked.sent, [], 'a queue with no turn end since sends nothing by itself')
})

test('after an app restart the restored session sends nothing by itself and keeps its messages', async () => {
  const before = await setup({ shown: 'run-2' })
  await before.turnEnd()
  const restored = await setup({ queued: [], keepStorage: true, newLaunch: true })
  assert.deepEqual(restored.sent, [])
  assert.equal(restored.store.get('run-1').items.length, 2)
})

// run.queueWaitingEdit is only for a turn end this window's chip edit held back:
// an open edit alone keeps the usual notice.
test('chips waiting after a restart keep the usual notice, also with a chip edit open', async () => {
  const before = await setup({ shown: 'run-2' })
  await before.turnEnd()
  const { q } = await setup({ queued: [], keepStorage: true, newLaunch: true })
  assert.equal(q.queueNotice.value, 'run.queueWaiting')
  q.startQueuedEdit(q.queuedMessages.value[0].id)
  q.queuedEditText.value = '/model sonnet'
  await settle()
  assert.equal(q.queueNotice.value, 'run.queueWaiting')
})

// UX-210: the sending window's turn end would send the old text over an edit open in another window.
test('a window that does not send the queue opens no chip edit, and its turn end sends nothing', async () => {
  const { q, sent, turnEnd } = await setup({ owner: 'session-run-1' })
  assert.equal(q.chipsEditable.value, false)
  q.startQueuedEdit(q.queuedMessages.value[0].id)
  assert.equal(q.editingQueuedId.value, null)
  await turnEnd()
  assert.deepEqual([q.queueNotice.value, sent], ['run.queueWaiting', []])
})

test('chips are editable only in the window that sends the queue; a failed lookup leaves them editable', async () => {
  for (const [owner, editable] of [['session-run-1', false], ['main', true], [new Error('lookup failed'), true]]) {
    const { q } = await setup({ owner })
    assert.equal(q.chipsEditable.value, editable, String(owner))
  }
})

test('losing the sending role closes an open chip edit like a blur: saved, or the old text kept on a refused command; nothing sent', async () => {
  for (const [text, chips] of [
    ['fix the test, but keep the old fixture', ['fix the test, but keep the old fixture', 'second']],
    ['/model sonnet', ['first', 'second']],
  ]) {
    const { q, store, sent } = await setup()
    q.startQueuedEdit(q.queuedMessages.value[0].id)
    q.queuedEditText.value = text
    globalThis.__owner = 'session-run-1'
    await windowsChanged()
    assert.equal(q.editingQueuedId.value, null, text)
    assert.equal(q.chipsEditable.value, false, text)
    assert.deepEqual(store.get('run-1').items.map((i) => i.draft.text), chips, text)
    assert.deepEqual(sent, [], text)
    assert.equal(!!store.get('run-1').due, false, text)
  }
})

test('the sending role coming back makes chips editable again without a session switch', async () => {
  const { q } = await setup({ owner: 'session-run-1' })
  const firstId = q.queuedMessages.value[0].id
  q.startQueuedEdit(firstId)
  assert.equal(q.editingQueuedId.value, null)
  globalThis.__owner = 'main'
  await windowsChanged()
  assert.equal(q.chipsEditable.value, true)
  q.startQueuedEdit(firstId)
  assert.deepEqual([q.editingQueuedId.value, q.queuedEditText.value], [firstId, 'first'])
})

test('a closed pop-out gives the role back even when nobody announces it', async () => {
  const { q } = await setup({ owner: 'session-run-1' })
  assert.ok(globalThis.__destroyed.has('session-run-1'))
  globalThis.__owner = 'main'
  await closeWindow('session-run-1')
  assert.equal(q.chipsEditable.value, true)
})

test('an older, slower sender lookup does not overwrite a newer one', async () => {
  const { q } = await setup()
  let calls = 0
  globalThis.__owner = () => (calls++ === 0 ? new Promise((r) => setTimeout(() => r('session-run-1'), 60)) : 'main')
  void windowsChanged()
  await windowsChanged()
  await new Promise((r) => setTimeout(r, 100))
  assert.equal(q.chipsEditable.value, true)
})

// UX-172: a queued message keeps the composer's picks of the moment it was queued.
const claudePicks = { engine: 'claude', permissionMode: 'plan', model: 'opus', effort: 'high' }

test('Queue stores the picks of that moment with the message', async () => {
  const { q, store, deps } = await setup({ queued: [], nowPicks: claudePicks })
  deps.followUpInput.value = 'later'
  q.handleQueue()
  await settle()
  assert.deepEqual(store.get('run-1').items.map((i) => i.picks), [claudePicks])
})

test('a turn end sends the head with its stored picks, not the composer\'s current ones', async () => {
  const { sent, sentPicks, turnEnd } = await setup({ picks: claudePicks, nowPicks: { engine: 'claude', permissionMode: 'bypassPermissions' } })
  await turnEnd()
  assert.deepEqual(sent, [['run-1', 'first']])
  assert.deepEqual(sentPicks, [claudePicks])
})

test('a message queued before picks were stored goes with the composer\'s picks (none passed)', async () => {
  const { sent, sentPicks, turnEnd } = await setup()
  await turnEnd()
  assert.deepEqual(sent, [['run-1', 'first']])
  assert.deepEqual(sentPicks, [undefined])
})

test('a head queued for another engine is not sent: the queue is held failed, with a toast', async () => {
  const { q, store, sent, turnEnd, errors } = await setup({ picks: { engine: 'codex', permissionMode: 'default' } })
  await turnEnd()
  assert.deepEqual(sent, [])
  assert.equal(store.get('run-1').hold, 'failed')
  assert.deepEqual(store.get('run-1').items.map((i) => i.draft.text), ['first', 'second'])
  assert.deepEqual(errors, ['run.queueEngineChanged'])
  assert.equal(q.queueNotice.value, 'run.queueHeldFailed')
})

test('over budget and queued for another engine: the engine is told first, as in the background', async () => {
  for (const shown of ['run-1', 'run-2']) {
    const { q, store, sent, currentRunId, turnEnd, errors } = await setup({ shown, budgetOver: true, picks: { engine: 'codex', permissionMode: 'default' } })
    await turnEnd()
    currentRunId.value = 'run-1'
    await settle()
    assert.deepEqual(sent, [], shown)
    assert.equal(store.get('run-1').hold, 'failed', shown)
    assert.deepEqual(errors, ['run.queueEngineChanged'], shown)
    assert.equal(q.queueNotice.value, 'run.queueHeldFailed', shown)
  }
})

// A refused save of the chip edit that held the turn end spends it in storage:
// a reload, a pop-out taking the queue (a new store and composer over the same
// localStorage) and the main window's background send all find nothing due.
test('a turn end spent by a refused chip save is not sent by a reload or the background send', async () => {
  const { q, store, sent, busy, turnEnd } = await setup({ picks: claudePicks })
  busy.value = true
  await settle()
  q.startQueuedEdit(q.queuedMessages.value[0].id)
  q.queuedEditText.value = '/model sonnet'
  busy.value = false
  await turnEnd()
  assert.deepEqual(sent, [], 'the open edit holds the turn end')
  q.saveQueuedEdit()
  assert.equal(!!store.get('run-1').due, false)
  const background = store.takeBackgroundDue('run-1', { runEngine: 'claude', overBudget: false })
  assert.equal(background.outcome, 'none')
  assert.deepEqual(store.get('run-1').items.map((i) => i.draft.text), ['first', 'second'])
  const reloaded = await setup({ queued: [], keepStorage: true })
  assert.deepEqual(reloaded.sent, [])
  assert.deepEqual(reloaded.store.get('run-1').items.map((i) => i.draft.text), ['first', 'second'])
  assert.equal(reloaded.q.queueNotice.value, 'run.queueWaiting')
})

// Wiring (the repo has no store-mount tests): static checks on the sources.
const src = (p) => fs.readFileSync(path.join(root, p), 'utf8')

test('the main window marks the queue of every run whose turn ends', () => {
  const body = src('src/composables/useMainWindowEvents.ts').match(/async function listenMainWindowEvents\(\) \{[\s\S]*?\n {2}\}\n/)
  assert.ok(body, 'listenMainWindowEvents not found')
  assert.match(body[0], /live\.onAnyDone\(\(runId, projectId, status\) => \{\n\s*queueStore\.markTurnEnd\(runId, status\)\n\s*if \(IS_MAIN_APP_WINDOW\) void autoSend\.turnEnded\(runId, projectId, status\)/)
})

test('the main window drops the due marks once per app launch, in setup, before any composer mounts', () => {
  const events = src('src/composables/useMainWindowEvents.ts')
  const setupBody = events.slice(events.indexOf('export function useMainWindowEvents()'), events.indexOf('async function listenMainWindowEvents()'))
  assert.match(setupBody, /if \(IS_MAIN_APP_WINDOW && isNewAppLaunch\(\)\) queueStore\.clearDueMarks\(\)/)
  assert.match(src('src/App.vue'), /useMainWindowEvents\(\)/)
})

test('the composer no longer sends from a bare run:done, only from the due mark', () => {
  const composer = src('src/components/sessions/useComposerQueue.ts')
  const onDone = composer.match(/live\.onAnyDone\(\(([\s\S]*?)\n {2}\}\)\)/)
  assert.ok(onDone, 'onAnyDone subscriber not found')
  assert.ok(!onDone[1].includes('drainQueue'), 'a run:done must not drain here: the due mark does, once')
  assert.match(composer, /isDueToSend\(runQueue\.value, turnBusy\.value \|\| sendingFollowUp\.value\)/)
})

test('a missed run:done settled by the reconcile pass is announced with the status read from the DB', () => {
  const body = src('src/stores/liveRuns.ts').match(/async function reconcileRunning\(\) \{[\s\S]*?\n {2}\}\n/)
  assert.ok(body, 'reconcileRunning not found')
  const calls = body[0].match(/notifyAnyDone\(id, [^)]*\)/g) ?? []
  assert.equal(calls.length, 2, 'both a settled session and a row with no session are announced')
  for (const call of calls) assert.ok(call.includes('endedAs'), `${call} must pass the status the DB ended with`)
  assert.match(body[0], /const endedAs = dbStatus && TERMINAL_STATUSES\.has\(dbStatus\) \? dbStatus : null/)
})
