// A chip's Send now: while a turn runs it goes into that turn as a steer (like
// the composer's Steer), quotes and attachments included; with Steer off, or
// with no turn running (none at all, or only background tasks left), it is a
// plain send.
// Loads the real useComposerQueue and queue store, imports rewritten to
// absolute paths or stubs, Tauri's invoke stubbed.
// Run: node --test src/lib/__tests__/composerQueueSendNow.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { queuesOnEnter } from '../agentWait.ts'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const f = (p) => pathToFileURL(p).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'composer-queue-send-now-'))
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
const webviewStub = write('webview.mjs', "export function getCurrentWebviewWindow() { throw new Error('no tauri') }")
const quoteStub = write('quoteAppend.mjs', "export async function composerWindowLabel() { return 'main' }")
// This window sends the queue (UX-210: only that window edits a chip).
const senderStub = write('useQueueSender.mjs', `import { ref } from '${vue}'\nexport const useQueueSender = () => ref(true)`)
const composerFile = write('useComposerQueue.ts', fs.readFileSync(path.join(root, 'src/components/sessions/useComposerQueue.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from 'vue'", `from '${vue}'`)
  .replace("from '@tauri-apps/api/webviewWindow'", `from '${f(webviewStub)}'`)
  .replace("from '@/lib/tauri'", `from '${f(tauriStub)}'`)
  .replace("from '@/lib/quoteAppend'", `from '${f(quoteStub)}'`)
  .replace("from './useQueueSender'", `from '${f(senderStub)}'`)
  .replace("from '@/lib/messageQueue'", `from '${u('src/lib/messageQueue.ts')}'`)
  .replace("from '@/lib/steerReturn'", `from '${u('src/lib/steerReturn.ts')}'`)
  .replace("from '@/lib/steerPicks'", `from '${u('src/lib/steerPicks.ts')}'`)
  .replace("from '@/lib/backendError'", `from '${u('src/lib/backendError.ts')}'`)
  .replace("from '@/lib/agentWait'", `from '${u('src/lib/agentWait.ts')}'`)
  .replace("from '@/lib/slashCommand'", `from '${u('src/lib/slashCommand.ts')}'`)
  .replace("from '@/lib/limitResume'", `from '${u('src/lib/limitResume.ts')}'`)
  .replace("from '@/stores/messageQueue'", `from '${f(storeFile)}'`))

const stored = new Map()
globalThis.localStorage = { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => { stored.set(k, v) } }
globalThis.window = { addEventListener: () => {} }

const { createPinia, setActivePinia } = await import(pinia)
const { ref, computed } = await import(vue)
const warn = console.warn
console.warn = () => {}
after(() => { console.warn = warn })

const png = { media_type: 'image/png', data: 'iVBORw0KGgo=' }
const quote = { id: 'q1', kind: 'text', excerpt: 'quoted line' }
const settle = () => new Promise((r) => setTimeout(r, 50))

let n = 0
/** The composer queue of run-1 with one queued message; `busy` = a turn is running; `onBudget` runs inside the drain's budget check; `session` = the run's state when the composer opens. */
async function setup({ busy = true, steerOn = true, picks = null, engine = 'claude', onBudget = () => {}, session = null } = {}) {
  stored.clear()
  setActivePinia(createPinia())
  const files = new Map() // saved image path → base64
  globalThis.__invoke = async (cmd, args) => {
    if (cmd === 'save_pasted_image') {
      const p = `/pastes/${args.runId}/image-${files.size}.png`
      files.set(p, args.data)
      return p
    }
    if (cmd === 'read_file_base64') return { media_type: 'image/png', data: files.get(args.path) }
    throw new Error(`unexpected ${cmd}`)
  }
  const { useComposerQueue } = await import(`${f(composerFile)}?${n++}`)
  const sent = [], opened = [], notices = [], asked = []
  const turnBusy = ref(busy)
  const core = {
    t: (k) => k,
    toast: { error: () => {}, info: (m) => notices.push(m) },
    live: { onAnyDone: () => () => {} },
    features: { isOn: (id) => id === 'sessions.steer' && steerOn },
    currentRunId: ref('run-1'), currentRun: ref({ engine }), loadedRunEngine: ref(''),
    effectiveEngine: ref(engine), session: ref(session),
    runsStore: { refreshMeta: async () => {} }, projectId: ref('p1'),
  }
  const deps = {
    turnBusy: computed(() => turnBusy.value), sendingFollowUp: ref(false), editingMessage: computed(() => null),
    mentionOpen: ref(false), slashOpen: ref(false), followUpInput: ref('fix the test'),
    pendingImages: ref([{ ...png, url: 'blob:x' }]), pendingFiles: ref([{ name: 'a.ts', path: '/repo/a.ts' }]),
    draftQuotes: ref([quote]), draftSideChats: ref([]),
    sendMessage: async (id, take, steer = false, sentWith) => { sent.push({ id, steer, message: take(), picks: sentWith }); return 'sent' },
    budgetIsOver: async () => { onBudget(); return false }, showQuotaNotice: async () => false, focusComposer: () => {},
    queuePicks: () => picks, openForSlash: (cmd) => opened.push(cmd), askFromSlash: (text) => asked.push(text),
  }
  const q = useComposerQueue(core, deps)
  q.handleQueue()
  await settle()
  return { q, sent, opened, notices, asked, deps, turnBusy, core }
}

async function sendNow(q) {
  await q.sendQueuedNow(q.queuedMessages.value[0].id)
}

test('Send now while a turn runs steers it, with its quote, image and file', async () => {
  const { q, sent } = await setup()
  await sendNow(q)
  assert.equal(sent.length, 1)
  const [{ id, steer, message }] = sent
  assert.equal(id, 'run-1')
  assert.equal(steer, true)
  assert.equal(message.text, 'fix the test')
  assert.deepEqual(message.quotes, [quote])
  assert.deepEqual(message.images, [png])
  assert.deepEqual(message.filePaths, ['/repo/a.ts'])
  assert.deepEqual(q.queuedMessages.value, [])
})

test('Send now goes with the stored picks (UX-172)', async () => {
  const same = { engine: 'claude', permissionMode: 'plan' }
  const kept = await setup({ busy: false, picks: same })
  await sendNow(kept.q)
  assert.deepEqual(kept.sent.map((s) => s.picks), [same])
})

test('Send now with Steer off waits for the turn as before', async () => {
  const { q, sent } = await setup({ steerOn: false })
  await sendNow(q)
  assert.deepEqual(sent.map((s) => s.steer), [false])
})

test('Send now with no turn running (or only background tasks left) is a plain send', async () => {
  const { q, sent } = await setup({ busy: false })
  await sendNow(q)
  assert.deepEqual(sent.map((s) => s.steer), [false])
})

test('the Send now tooltip says it steers a running turn, in en and vi', () => {
  for (const [lang, word] of [['en', 'Steer'], ['vi', 'Steer']]) {
    const run = JSON.parse(fs.readFileSync(path.join(root, `src/i18n/locales/${lang}/run.json`), 'utf8'))
    assert.match(run.queuedSendNow, new RegExp(word), `${lang} queuedSendNow`)
  }
})

// A chip edited to a command the composer refuses keeps its text: /model and
// /effort open the model picker, a command Codex lacks gets the composer's notice.
test('a queued message edited to /model, /effort or a command Codex lacks keeps its old text', async () => {
  const edit = async (text, engine) => {
    const r = await setup({ engine })
    r.q.startQueuedEdit(r.q.queuedMessages.value[0].id)
    r.q.queuedEditText.value = text
    r.deps.followUpInput.value = 'next draft'
    r.q.saveQueuedEdit()
    return { ...r, texts: r.q.queuedMessages.value.map((m) => m.text) }
  }
  const model = await edit('/model sonnet', 'claude')
  assert.deepEqual([model.texts, model.opened, model.q.editingQueuedId.value], [['fix the test'], ['model'], null])
  // The composer draft is not the chip's: it is left alone.
  assert.equal(model.deps.followUpInput.value, 'next draft')
  const effort = await edit('/effort high', 'codex')
  assert.deepEqual([effort.texts, effort.opened], [['fix the test'], ['effort']])
  const usage = await edit('/usage', 'codex')
  assert.deepEqual([usage.texts, usage.opened, usage.notices], [['fix the test'], [], ['run.codexSlashUnsupported']])
  const plain = await edit('fix the other test', 'codex')
  assert.deepEqual([plain.texts, plain.opened, plain.notices], [['fix the other test'], [], []])
})

// A turn that ends while a chip's edit box holds a refused command takes
// nothing and says nothing: the user's own save refuses, as above.
test('a turn end with a chip edit open on /model or a command Codex lacks sends nothing and keeps the edit', async () => {
  const turnEnd = async (text, engine) => {
    const r = await setup({ engine })
    r.q.startQueuedEdit(r.q.queuedMessages.value[0].id)
    r.q.queuedEditText.value = text
    r.q.queueStore.markTurnEnd('run-1', 'done')
    r.turnBusy.value = false
    await settle()
    return { ...r, texts: r.q.queuedMessages.value.map((m) => m.text) }
  }
  for (const [text, engine] of [['/model sonnet', 'claude'], ['/effort high', 'codex'], ['/usage', 'codex']]) {
    const r = await turnEnd(text, engine)
    assert.deepEqual([r.sent, r.opened, r.notices, r.texts], [[], [], [], ['fix the test']], text)
    assert.deepEqual([r.q.editingQueuedId.value, r.q.queuedEditText.value], [r.q.queuedMessages.value[0].id, text], text)
  }
  const saved = await turnEnd('/model sonnet', 'claude')
  saved.q.saveQueuedEdit()
  assert.deepEqual([saved.opened, saved.texts, saved.q.editingQueuedId.value], [['model'], ['fix the test'], null])
  // This composer stays alive and its refused save spent run-1's mark: off run-1, it can't drain the next setup's queue.
  saved.core.currentRunId.value = null
  // Any other text is saved and sent, as before.
  const plain = await turnEnd('fix the other test', 'codex')
  assert.deepEqual([plain.sent.map((s) => s.message.text), plain.opened, plain.notices], [['fix the other test'], [], []])
})

// Closing that edit without a refusal runs the turn end that waited: Esc sends
// the old text, a save the new one. A refused save keeps the chip for the user.
test('closing a chip edit left open over a turn end sends as that turn end would, unless the save is refused', async () => {
  const close = async (how, { background = false } = {}) => {
    const r = await setup({ engine: 'claude' })
    r.q.startQueuedEdit(r.q.queuedMessages.value[0].id)
    r.q.queuedEditText.value = '/model sonnet'
    if (background) {
      // A turn end while background tasks keep the session up: no `run:done`, no mark from the main window.
      r.core.session.value = { background: { turnDone: false } }
      await settle()
      r.core.session.value = { background: { turnDone: true } }
    } else r.q.queueStore.markTurnEnd('run-1', 'done')
    r.turnBusy.value = false
    await settle()
    assert.deepEqual([r.sent, r.opened], [[], []], `${how}: nothing at the turn end`)
    if (background) assert.equal(r.q.queueStore.get('run-1').due, true, 'the background turn end is kept for the close')
    if (how === 'cancel') r.q.cancelQueuedEdit()
    if (how === 'rewrite') { r.q.queuedEditText.value = 'fix the lint'; r.q.saveQueuedEdit() }
    if (how === 'refused') r.q.saveQueuedEdit()
    await settle()
    return { sent: r.sent.map((s) => s.message.text), chips: r.q.queuedMessages.value.map((m) => m.text), due: !!r.q.queueStore.get('run-1').due }
  }
  assert.deepEqual(await close('cancel'), { sent: ['fix the test'], chips: [], due: false })
  assert.deepEqual(await close('rewrite'), { sent: ['fix the lint'], chips: [], due: false })
  // The old text the user deleted is not sent: the refused save spends its turn end.
  assert.deepEqual(await close('refused'), { sent: [], chips: ['fix the test'], due: false })
  assert.deepEqual(await close('cancel', { background: true }), { sent: ['fix the test'], chips: [], due: false })
})

// The turn end a chip edit held back says so above the chips: the Session was
// open, the user's own edit kept the message (not run.queueWaiting's reason).
/** A turn end held by a chip edit left open on `text`; `second` queues another chip first. */
async function heldByEdit(text, engine, { second = false, background = false } = {}) {
  const r = await setup({ engine })
  if (second) r.q.queueStore.enqueue('run-1', { text: 'second', images: [], files: [] })
  r.q.startQueuedEdit(r.q.queuedMessages.value[0].id)
  r.q.queuedEditText.value = text
  if (background) {
    r.core.session.value = { background: { turnDone: false } }
    await settle()
    r.core.session.value = { background: { turnDone: true } }
  } else r.q.queueStore.markTurnEnd('run-1', 'done')
  r.turnBusy.value = false
  await settle()
  return r
}
const chipTexts = (q) => q.queuedMessages.value.map((m) => m.text)

test('a turn end held by a refused chip edit says so, and still does after the refused save, which spends the turn end', async () => {
  for (const [text, engine, notice] of [['/model sonnet', 'claude', []], ['/usage', 'codex', ['run.codexSlashUnsupported']]]) {
    const r = await heldByEdit(text, engine)
    assert.equal(r.q.queueNotice.value, 'run.queueWaitingEdit', `${text}: edit open`)
    assert.deepEqual(r.sent, [], text)
    r.q.saveQueuedEdit()
    await settle()
    assert.equal(r.q.queueNotice.value, 'run.queueWaitingEdit', `${text}: after the refused save`)
    assert.deepEqual([chipTexts(r.q), !!r.q.queueStore.get('run-1').due, r.sent, r.notices], [['fix the test'], false, [], notice], text)
  }
  const bg = await heldByEdit('/model sonnet', 'claude', { background: true })
  assert.deepEqual([bg.q.queueNotice.value, bg.sent], ['run.queueWaitingEdit', []])
})

// The refused save spent that turn end: showing the run again is not a send.
// The chips go out by hand, or one per later turn end.
const refusedSave = async (text, engine, opts) => {
  const r = await heldByEdit(text, engine, opts)
  r.q.saveQueuedEdit()
  await settle()
  return r
}
const switchAwayAndBack = async (r) => {
  r.q.queueStore.enqueue('run-2', { text: 'other', images: [], files: [] })
  r.core.currentRunId.value = 'run-2'
  await settle()
  r.core.currentRunId.value = 'run-1'
  await settle()
}

test('after a refused save of the edit that held the turn end, switching away and back sends nothing', async () => {
  for (const [text, engine] of [['/model sonnet', 'claude'], ['/usage', 'codex'], ['/btw x', 'codex']]) {
    const r = await refusedSave(text, engine)
    assert.deepEqual([r.sent, chipTexts(r.q), !!r.q.queueStore.get('run-1').due], [[], ['fix the test'], false], text)
    assert.equal(r.q.queueNotice.value, 'run.queueWaitingEdit', `${text}: after the refused save`)
    await switchAwayAndBack(r)
    assert.deepEqual([r.sent, chipTexts(r.q)], [[], ['fix the test']], `${text}: shown again`)
    assert.equal(r.q.queueNotice.value, 'run.queueWaiting', `${text}: shown again`)
  }
})

test('a background-task turn end held by a refused edit is spent by the refused save too', async () => {
  const r = await refusedSave('/model sonnet', 'claude', { background: true })
  assert.equal(!!r.q.queueStore.get('run-1').due, false)
  await switchAwayAndBack(r)
  assert.deepEqual([r.sent, chipTexts(r.q)], [[], ['fix the test']])
})

test('after a refused save the chips go by hand or at a later turn end, one per turn end', async () => {
  const later = await refusedSave('/model sonnet', 'claude', { second: true })
  later.turnBusy.value = true
  await settle()
  later.turnBusy.value = false
  later.q.queueStore.markTurnEnd('run-1', 'done')
  await settle()
  assert.deepEqual([later.sent.map((s) => s.message.text), chipTexts(later.q)], [['fix the test'], ['second']])
  const byHand = await refusedSave('/model sonnet', 'claude')
  await sendNow(byHand.q)
  assert.deepEqual([byHand.sent.map((s) => s.message.text), chipTexts(byHand.q)], [['fix the test'], []])
})

test('a refused save while no turn end is held leaves the mark as it was', async () => {
  // A turn end marked while the turn still shows as running (a late `run:done`): the edit did not hold it.
  const r = await setup({ engine: 'claude' })
  r.q.startQueuedEdit(r.q.queuedMessages.value[0].id)
  r.q.queuedEditText.value = '/model sonnet'
  r.q.queueStore.markTurnEnd('run-1', 'done')
  r.q.saveQueuedEdit()
  assert.equal(r.q.queueStore.get('run-1').due, true)
  r.turnBusy.value = false
  await settle()
  assert.deepEqual(r.sent.map((s) => s.message.text), ['fix the test'])
  const unmarked = await setup({ engine: 'claude' })
  unmarked.q.startQueuedEdit(unmarked.q.queuedMessages.value[0].id)
  unmarked.q.queuedEditText.value = '/model sonnet'
  unmarked.q.saveQueuedEdit()
  assert.equal(unmarked.q.queueStore.get('run-1').due, undefined)
})

test('closing the edit that held a turn end sends the head; the next chip shows the usual notice', async () => {
  for (const how of ['cancel', 'rewrite']) {
    const r = await heldByEdit('/model sonnet', 'claude', { second: true })
    if (how === 'cancel') r.q.cancelQueuedEdit()
    else { r.q.queuedEditText.value = 'fix the lint'; r.q.saveQueuedEdit() }
    await settle()
    assert.deepEqual([r.sent.map((s) => s.message.text), chipTexts(r.q)], [[how === 'cancel' ? 'fix the test' : 'fix the lint'], ['second']], how)
    assert.equal(r.q.queueNotice.value, 'run.queueWaiting', how)
  }
})

test('a chip sent by hand after a held turn end leaves no stale notice for a later turn end', async () => {
  const r = await heldByEdit('/model sonnet', 'claude', { second: true })
  r.q.saveQueuedEdit()
  await sendNow(r.q)
  // The head was taken by hand, so the mark is spent: the edit is no longer why the chips wait.
  assert.notEqual(r.q.queueNotice.value, 'run.queueWaitingEdit')
  r.turnBusy.value = true
  await settle()
  r.turnBusy.value = false
  await settle()
  r.q.queueStore.markTurnEnd('run-1', 'done')
  // Read before the due drain runs: the flag of the old turn end must be gone.
  assert.equal(r.q.queueNotice.value, 'run.queueWaiting')
})

// A turn another surface (a conductor wake, a remote send) starts while the
// drain awaits its checks is not held by the edit: once it ends, the notice
// must not say the user was editing.
test('a turn started while a turn end drains is not remembered as held by the chip edit', async () => {
  let fired = false
  let r = null
  const onBudget = () => { if (r && !fired) { fired = true; r.turnBusy.value = true } }
  r = await setup({ engine: 'claude', onBudget })
  r.q.queueStore.enqueue('run-1', { text: 'second', images: [], files: [] })
  r.q.startQueuedEdit(r.q.queuedMessages.value[0].id)
  r.q.queuedEditText.value = '/model sonnet'
  r.q.queueStore.markTurnEnd('run-1', 'done')
  r.turnBusy.value = false
  await settle()
  assert.equal(fired, true, 'the other turn started during the drain')
  r.q.cancelQueuedEdit()
  r.turnBusy.value = false
  r.q.queueStore.markTurnEnd('run-1', 'done')
  // Read before the due drain runs: no edit is open and none held this turn end.
  assert.notEqual(r.q.queueNotice.value, 'run.queueWaitingEdit')
})

test('a hold over a turn end held by a chip edit keeps its own notice; a running turn shows none', async () => {
  const hold = async (apply) => {
    const r = await heldByEdit('/model sonnet', 'claude')
    apply(r)
    return r.q.queueNotice.value
  }
  const head = (r) => r.q.queueStore.get('run-1').items[0]
  assert.equal(await hold((r) => r.q.queueStore.requeue('run-1', head(r), 'budget')), 'run.queueHeldBudget')
  assert.equal(await hold((r) => r.q.queueStore.requeue('run-1', head(r), 'steer')), 'run.queueHeldSteer')
  assert.equal(await hold((r) => r.q.queueStore.markTurnEnd('run-1', 'failed')), 'run.queueHeldFailed')
  assert.equal(await hold((r) => r.q.queueStore.markTurnEnd('run-1', 'cancelled')), 'run.queueHeldCancelled')
  assert.equal(await hold((r) => { r.turnBusy.value = true }), '')
})

test('switching Sessions forgets the held turn end; run-1 shown again sends as before', async () => {
  const r = await heldByEdit('/model sonnet', 'claude')
  r.q.queueStore.enqueue('run-2', { text: 'other', images: [], files: [] })
  r.core.currentRunId.value = 'run-2'
  await settle()
  assert.equal(r.q.queueNotice.value, 'run.queueWaiting')
  r.core.currentRunId.value = 'run-1'
  assert.equal(r.q.queueNotice.value, 'run.queueWaiting')
  await settle()
  assert.deepEqual(r.sent.map((s) => s.message.text), ['fix the test'])
})

test('the held-by-edit notice exists in en and vi and differs from queueWaiting', () => {
  for (const lang of ['en', 'vi']) {
    const run = JSON.parse(fs.readFileSync(path.join(root, `src/i18n/locales/${lang}/run.json`), 'utf8'))
    assert.equal(typeof run.queueWaitingEdit, 'string', `${lang} queueWaitingEdit`)
    assert.ok(run.queueWaitingEdit.trim(), `${lang} queueWaitingEdit`)
    assert.notEqual(run.queueWaitingEdit, run.queueWaiting, lang)
  }
})

// `/btw` goes to the side chat at once, from Enter / Queue while a turn runs as
// from Send or Steer (both call refusedSlash first): never parked, never sent.
test('a typed /btw is handed to the side chat, not queued or sent; the attachments stay', async () => {
  const { q, sent, asked, deps, opened } = await setup()
  deps.followUpInput.value = '/btw why is CI red?'
  deps.pendingFiles.value = [{ name: 'b.ts', path: '/repo/b.ts' }]
  deps.draftQuotes.value = [quote]
  assert.equal(q.handleQueue(), undefined)
  await settle()
  assert.deepEqual(asked, ['/btw why is CI red?'])
  assert.deepEqual(q.queuedMessages.value.map((m) => m.text), ['fix the test'])
  assert.deepEqual([deps.pendingFiles.value.length, deps.draftQuotes.value], [1, [quote]])
  assert.equal(q.refusedSlash('/btw'), true)
  assert.deepEqual([asked, sent, opened], [['/btw why is CI red?', '/btw'], [], []])
})

test('a chip edited to /btw keeps its old text, with a notice', async () => {
  const { q, asked, notices, deps } = await setup()
  q.startQueuedEdit(q.queuedMessages.value[0].id)
  q.queuedEditText.value = '/btw a side question'
  deps.followUpInput.value = 'next draft'
  q.saveQueuedEdit()
  assert.deepEqual(q.queuedMessages.value.map((m) => m.text), ['fix the test'])
  assert.deepEqual([asked, notices, q.editingQueuedId.value], [[], ['run.sideChat.slashNotQueued'], null])
  assert.equal(deps.followUpInput.value, 'next draft')
})

test('a turn end with a chip edit open on /btw sends nothing and keeps the edit', async () => {
  const r = await setup()
  r.q.startQueuedEdit(r.q.queuedMessages.value[0].id)
  r.q.queuedEditText.value = '/btw x'
  r.q.queueStore.markTurnEnd('run-1', 'done')
  r.turnBusy.value = false
  await settle()
  assert.deepEqual([r.sent, r.asked, r.notices], [[], [], []])
  assert.deepEqual([r.q.editingQueuedId.value, r.q.queuedEditText.value], [r.q.queuedMessages.value[0].id, '/btw x'])
})

// A turn that ends while a background subagent still runs keeps the chips
// (BG-05): the subagent's result opens a wake turn, and the chip goes at that
// turn's end, once, with the notice saying why it waits meanwhile.
test('a turn end with a background subagent left waits for the wake turn, then sends once', async () => {
  const r = await setup()
  const agent = { taskId: 'a1', taskType: 'local_agent', description: 'qa', subagentType: 'g-qa' }
  const bash = { taskId: 'b1', taskType: 'local_bash', description: 'dev server', subagentType: null }
  const snapshot = async (turnDone, tasks) => {
    r.turnBusy.value = !turnDone
    r.core.session.value = { status: 'running', background: { turnDone, tasks } }
    await settle()
  }
  await snapshot(false, [agent, bash])
  await snapshot(true, [agent, bash])
  assert.deepEqual([r.sent, chipTexts(r.q)], [[], ['fix the test']], 'the turn end with the agent left')
  assert.equal(r.q.queueNotice.value, 'run.queueWaitingAgents')
  await snapshot(true, [bash])
  assert.deepEqual([r.sent, chipTexts(r.q)], [[], ['fix the test']], 'the agent ended with no turn')
  assert.equal(r.q.queueNotice.value, '')
  await snapshot(false, [bash])
  assert.deepEqual(r.sent, [], 'never into the wake turn')
  await snapshot(true, [bash])
  await snapshot(true, [bash])
  assert.deepEqual([r.sent.map((s) => [s.message.text, s.steer]), chipTexts(r.q)], [[['fix the test', false]], []])
})

// The idle window (the last subagent ended, no wake turn yet): Enter queues
// behind the waiting head chip instead of overtaking it, and the chip's own Send
// still goes at once as a plain follow-up.
test('in the idle window Enter queues behind the head chip, and the chip Send still goes at once', async () => {
  const r = await setup()
  const agent = { taskId: 'a1', taskType: 'local_agent', description: 'qa', subagentType: 'g-qa' }
  const snapshot = async (turnDone, tasks) => {
    r.turnBusy.value = !turnDone
    r.core.session.value = { status: 'running', background: { turnDone, tasks } }
    await settle()
  }
  await snapshot(false, [agent])
  await snapshot(true, [agent])
  await snapshot(true, [])
  assert.equal(r.q.agentWait.value, 'idle')
  const { status, background } = r.core.session.value
  assert.equal(queuesOnEnter(status, background, r.q.agentWait.value), true, 'Enter queues')
  await sendNow(r.q)
  assert.deepEqual([r.sent.map((s) => [s.message.text, s.steer]), chipTexts(r.q)], [[['fix the test', false]], []])
  await snapshot(false, []) // the follow-up's turn starts: the fallback wait is off
  assert.equal(r.q.agentWait.value, 'none')
})

// The primary button queues exactly when its click does, so its label and title
// cannot say Send while the click queues (a turn runs, subagents run, or the idle window).
test('the primary button says Queue exactly when its click queues', () => {
  const src = fs.readFileSync(path.join(root, 'src/components/sessions/useRunComposer.ts'), 'utf8')
  const vue = fs.readFileSync(path.join(root, 'src/components/sessions/RunComposer.vue'), 'utf8')
  const block = (text, head) => {
    const start = text.indexOf(head)
    assert.ok(start > 0, `${head} not found`)
    return text.slice(start, text.indexOf('\n\n', start))
  }
  assert.match(src, /const queuesOnSend = computed\(\(\) => queuesOnEnter\(currentStatus\.value, session\.value\?\.background, agentWait\.value\)\)/)
  assert.match(src, /const primaryQueues = computed\(\(\) => !editingMessage\.value && queuesOnSend\.value\)/)
  assert.match(block(src, 'function handlePrimaryAction()'), /if \(primaryQueues\.value\) \{ handleQueue\(\); return \}/)
  assert.match(block(src, 'const chatSendLabel = computed('), /if \(primaryQueues\.value\) return t\('run\.queue'\)/)
  assert.match(block(src, 'const chatPlaceholder = computed('), /queuesOnSend\.value \? 'run\.chatPlaceholderAgents'/)
  // A turn runs: its end; no turn (agents, idle window): the agents' results.
  assert.match(block(vue, 'const primaryTitle = computed('), /primaryQueues\.value\s*\?\s*t\(turnBusy\.value \? 'run\.queueTitle' : 'run\.queueAgentsTitle'\)/)
  assert.match(src, /turnBusy: queuesOnSend, editingMessage/, 'Enter queues on the same predicate')
})

// A session opened while its background subagent runs (mount, run switch,
// reload) waits on it from the start: nothing goes at the opening, the notice
// says why, and the chip goes once at the wake turn's end.
test('opened while a background subagent runs, the queue waits for it, then sends once', async () => {
  const agent = { taskId: 'a1', taskType: 'local_agent', description: 'qa', subagentType: 'g-qa' }
  const bash = { taskId: 'b1', taskType: 'local_bash', description: 'dev server', subagentType: null }
  const r = await setup({ busy: false, session: { status: 'running', background: { turnDone: true, tasks: [agent, bash] } } })
  assert.equal(r.q.agentWait.value, 'agents')
  assert.deepEqual([r.sent, chipTexts(r.q)], [[], ['fix the test']], 'nothing goes at the opening')
  assert.equal(r.q.queueNotice.value, 'run.queueWaitingAgents')
  const snapshot = async (turnDone, tasks) => {
    r.turnBusy.value = !turnDone
    r.core.session.value = { status: 'running', background: { turnDone, tasks } }
    await settle()
  }
  await snapshot(true, [bash])
  assert.equal(r.q.agentWait.value, 'idle')
  assert.deepEqual([r.sent, chipTexts(r.q)], [[], ['fix the test']], 'the agent ended with no turn')
  await snapshot(false, [bash])
  assert.deepEqual(r.sent, [], 'never into the wake turn')
  await snapshot(true, [bash])
  assert.deepEqual([r.sent.map((s) => [s.message.text, s.steer]), chipTexts(r.q)], [[['fix the test', false]], []])
})

test('a turn end with only a background Bash left sends at once, as before', async () => {
  const r = await setup()
  const bash = { taskId: 'b1', taskType: 'local_bash', description: 'dev server', subagentType: null }
  r.core.session.value = { status: 'running', background: { turnDone: false, tasks: [bash] } }
  await settle()
  r.turnBusy.value = false
  r.core.session.value = { status: 'running', background: { turnDone: true, tasks: [bash] } }
  await settle()
  assert.deepEqual(r.sent.map((s) => s.message.text), ['fix the test'])
})

test('the background agents notice counts them, in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const run = JSON.parse(fs.readFileSync(path.join(root, `src/i18n/locales/${lang}/run.json`), 'utf8'))
    assert.match(run.queueWaitingAgents, /^[^|]*\{count\}[^|]* \| [^|]*\{count\}[^|]*$/, `${lang} queueWaitingAgents`)
    assert.ok(run.chatPlaceholderAgents.includes('{engine}'), `${lang} chatPlaceholderAgents`)
    assert.ok(run.queueAgentsTitle && run.queueAgentsTitle !== run.queueTitle, `${lang} queueAgentsTitle`)
  }
})
