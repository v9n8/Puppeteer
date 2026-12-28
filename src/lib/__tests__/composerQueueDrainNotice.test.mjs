// While this composer drains a turn end of the run it shows, the chips are not
// "waiting" (the Session is open): no run.queueWaiting / run.queueWaitingEdit
// from the start of the drain until it sends or gives up. A hold's own notice is
// never hidden, and the drain never leaves the notice hidden once it settles.
// Loads the real useComposerQueue and queue store, imports rewritten to
// absolute paths or stubs, Tauri's invoke stubbed.
// Run: node --test src/lib/__tests__/composerQueueDrainNotice.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const f = (p) => pathToFileURL(p).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'composer-queue-drain-notice-'))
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
const bgStub = write('backgroundTasks.mjs', 'export function turnJustEnded(prev, next) { return !!prev && !prev.turnDone && !!next?.turnDone }')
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
  .replace("from '@/lib/backgroundTasks'", `from '${f(bgStub)}'`)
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
const settle = () => new Promise((r) => setTimeout(r, 50))

let n = 0
/**
 * The composer queue of run-1, a turn running, one chip queued (`text`, `images`).
 * `on.budget` / `on.read` run inside the drain's budget check and image read-back
 * (a pending promise from `on.read` holds the read there); `on.over` answers the
 * budget check (a pending promise holds the drain there).
 */
async function setup({ text = 'fix the test', images = [png] } = {}) {
  stored.clear()
  setActivePinia(createPinia())
  const on = { budget: () => {}, read: () => {}, over: async () => false }
  const files = new Map() // saved image path → base64
  globalThis.__invoke = async (cmd, args) => {
    if (cmd === 'save_pasted_image') {
      const p = `/pastes/${args.runId}/image-${files.size}.png`
      files.set(p, args.data)
      return p
    }
    if (cmd === 'read_file_base64') {
      await on.read()
      if (!files.has(args.path)) throw new Error('No such file')
      return { media_type: 'image/png', data: files.get(args.path) }
    }
    throw new Error(`unexpected ${cmd}`)
  }
  const { useComposerQueue } = await import(`${f(composerFile)}?${n++}`)
  const sent = [], errors = []
  const turnBusy = ref(true)
  const core = {
    t: (k) => k,
    toast: { error: (m) => errors.push(m), info: () => {} },
    live: { onAnyDone: () => () => {} },
    features: { isOn: () => false },
    currentRunId: ref('run-1'), currentRun: ref({ engine: 'claude' }), loadedRunEngine: ref(''),
    effectiveEngine: ref('claude'), session: ref(null),
    runsStore: { refreshMeta: async () => {} }, projectId: ref('p1'),
  }
  const deps = {
    turnBusy: computed(() => turnBusy.value), sendingFollowUp: ref(false), editingMessage: computed(() => null),
    mentionOpen: ref(false), slashOpen: ref(false), followUpInput: ref(text),
    pendingImages: ref(images.map((img) => ({ ...img, url: 'blob:x' }))), pendingFiles: ref([]), draftQuotes: ref([]), draftSideChats: ref([]),
    sendMessage: async (id, take) => { sent.push(take().text); return 'sent' },
    budgetIsOver: () => { on.budget(); return on.over() }, showQuotaNotice: async () => false, focusComposer: () => {},
    queuePicks: () => null, openForSlash: () => true, askFromSlash: () => {},
  }
  const q = useComposerQueue(core, deps)
  q.handleQueue()
  await settle()
  const enqueue = (chip, runId = 'run-1') => q.queueStore.enqueue(runId, { text: chip, images: [], files: [] })
  // The run's turn ends on screen: the main window marks the queue, the turn stops.
  const turnEnd = async () => {
    q.queueStore.markTurnEnd('run-1', 'done')
    turnBusy.value = false
    await settle()
  }
  // The notice as each seam sees it, read synchronously inside the drain.
  const seen = []
  const record = () => seen.push(q.queueNotice.value)
  return { q, on, files, sent, errors, turnBusy, core, enqueue, turnEnd, seen, record }
}

test('no "waiting" notice while a turn end drains one chip', async () => {
  const r = await setup()
  r.on.budget = r.record
  await r.turnEnd()
  assert.deepEqual([r.seen, r.sent], [[''], ['fix the test']])
})

test('no "waiting" notice while a turn end drains, before and after the head is taken, with a second chip', async () => {
  const r = await setup()
  r.enqueue('second')
  r.on.budget = r.record
  r.on.read = r.record
  await r.turnEnd()
  assert.deepEqual([r.seen, r.sent], [['', ''], ['fix the test']])
})

test('a drain held by a refused chip edit gives the held-by-edit notice back once it returns', async () => {
  const r = await setup()
  r.q.startQueuedEdit(r.q.queuedMessages.value[0].id)
  r.q.queuedEditText.value = '/model sonnet'
  r.on.budget = r.record
  await r.turnEnd()
  assert.deepEqual([r.seen, r.sent], [[''], []])
  assert.equal(r.q.queueNotice.value, 'run.queueWaitingEdit')
})

// A count, not a flag: the drain that saves an open plain edit starts another
// (drainIfDue), which finds the mark spent and ends while the first still reads
// the head's image. Its end must not bring "waiting" back.
test('a drain started inside another ends first and the notice stays hidden until the outer one sends', async () => {
  const r = await setup()
  r.enqueue('second')
  r.q.startQueuedEdit(r.q.queuedMessages.value[0].id)
  r.q.queuedEditText.value = 'fix the lint'
  let budgetChecks = 0
  r.on.budget = () => { budgetChecks++ }
  let release = () => {}
  r.on.read = () => new Promise((resolve) => { release = resolve })
  await r.turnEnd()
  assert.equal(budgetChecks, 2, 'the nested drain ran its checks')
  assert.deepEqual([r.q.queueNotice.value, r.sent], ['', []])
  release()
  await settle()
  assert.deepEqual(r.sent, ['fix the lint'])
})

test('a switch while a turn end drains shows the new run\'s own notice at once', async () => {
  const r = await setup()
  r.enqueue('other', 'run-2')
  let release = () => {}
  r.on.over = () => new Promise((resolve) => { release = () => resolve(false) })
  await r.turnEnd()
  r.core.currentRunId.value = 'run-2'
  assert.equal(r.q.queueNotice.value, 'run.queueWaiting')
  release()
  await settle()
  assert.equal(r.q.queueNotice.value, 'run.queueWaiting')
  assert.deepEqual(r.sent, [])
})

test('a gone image-only head is dropped and the next chip sent, with no notice left hidden after', async () => {
  const r = await setup({ text: '' })
  r.enqueue('text B')
  r.enqueue('text C')
  r.files.clear() // the image file is gone
  await r.turnEnd()
  assert.deepEqual([r.sent, r.errors], [['text B'], ['run.queueImageOnlyDropped']])
  assert.equal(r.q.queueNotice.value, 'run.queueWaiting')
})

test('a drain that throws gives the notice back', async () => {
  const r = await setup()
  r.on.over = async () => { throw new Error('budget check failed') }
  // The drain runs detached (`void`): its rejection is unhandled, caught here instead of failing the run.
  const caught = []
  const runner = process.listeners('unhandledRejection')
  process.removeAllListeners('unhandledRejection')
  process.on('unhandledRejection', (e) => caught.push(e))
  try {
    await r.turnEnd()
  } finally {
    process.removeAllListeners('unhandledRejection')
    for (const l of runner) process.on('unhandledRejection', l)
  }
  assert.equal(caught.length, 1)
  assert.equal(r.q.queueNotice.value, 'run.queueWaiting')
})

test('a hold keeps its own notice while a background-task turn end drains', async () => {
  const head = (r) => r.q.queueStore.get('run-1').items[0]
  const holds = [
    [(r) => r.q.queueStore.requeue('run-1', head(r), 'steer'), 'run.queueHeldSteer'],
    [(r) => r.q.queueStore.markTurnEnd('run-1', 'failed'), 'run.queueHeldFailed'],
    [(r) => r.q.queueStore.markTurnEnd('run-1', 'cancelled'), 'run.queueHeldCancelled'],
    [(r) => r.q.queueStore.requeue('run-1', head(r), 'budget'), 'run.queueHeldBudget'],
  ]
  for (const [hold, notice] of holds) {
    const r = await setup()
    hold(r)
    r.on.budget = r.record
    // A turn end while background tasks keep the session up: no `run:done`, the composer drains.
    r.core.session.value = { background: { turnDone: false } }
    await settle()
    r.core.session.value = { background: { turnDone: true } }
    r.turnBusy.value = false
    await settle()
    assert.deepEqual(r.seen, [notice], notice)
  }
})

test('Esc on the edit that held a turn end sends the head with no "waiting" notice on the way', async () => {
  const r = await setup()
  r.enqueue('second')
  r.q.startQueuedEdit(r.q.queuedMessages.value[0].id)
  r.q.queuedEditText.value = '/model sonnet'
  await r.turnEnd()
  r.on.budget = r.record
  r.on.read = r.record
  r.q.cancelQueuedEdit()
  assert.equal(r.q.queueNotice.value, '')
  await settle()
  assert.deepEqual([r.seen, r.sent], [['', ''], ['fix the test']])
  assert.equal(r.q.queueNotice.value, 'run.queueWaiting')
})
