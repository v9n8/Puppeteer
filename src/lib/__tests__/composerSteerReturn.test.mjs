// A steer the engine refused (its turn ended first) comes back to the user,
// never lost: a chip's Send now puts the same chip back first; from the
// composer it goes back into the composer when this run is on screen and the
// composer is empty, else it is the run's first chip. Either way the queue is
// held: no turn end sends it by itself, and the notice says why. A steer whose
// fallback follow-up failed comes back the same way, held as failed.
// Loads the real useComposerQueue and queue store, imports rewritten to
// absolute paths or stubs, Tauri's invoke stubbed.
// Run: node --test src/lib/__tests__/composerSteerReturn.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const f = (p) => pathToFileURL(p).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'composer-steer-return-'))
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
const bgStub = write('backgroundTasks.mjs', 'export function turnJustEnded() { return false }')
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
const quote = { id: 'q1', kind: 'text', excerpt: 'quoted line' }
const settle = () => new Promise((r) => setTimeout(r, 50))
/** The message as the composer hands it over (`take`). */
const message = () => ({ text: 'use tabs', images: [png], filePaths: ['/repo/src/a.ts'], quotes: [quote] })

let n = 0
/** The composer of run-1 (Steer on, a turn running); `answer` is what each send returns. */
async function setup({ answer = 'returned', draft = '', picks = null } = {}) {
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
  const sent = []
  const toasts = []
  const applied = []
  const turnBusy = ref(true)
  const currentRunId = ref('run-1')
  let done = () => {}
  const core = {
    t: (k) => k,
    toast: { error: (m) => toasts.push(m), info: (m) => toasts.push(m) },
    live: { onAnyDone: (cb) => { done = cb; return () => {} } },
    features: { isOn: (id) => id === 'sessions.steer' },
    currentRunId, currentRun: ref({ engine: 'codex' }), loadedRunEngine: ref(''),
    effectiveEngine: ref('codex'), session: ref(null),
    runsStore: { refreshMeta: async () => {} }, projectId: ref('p1'),
  }
  const deps = {
    turnBusy: computed(() => turnBusy.value), sendingFollowUp: ref(false), editingMessage: computed(() => null),
    mentionOpen: ref(false), slashOpen: ref(false), followUpInput: ref(draft),
    pendingImages: ref([]), pendingFiles: ref([]), draftQuotes: ref([quote]), draftSideChats: ref([]),
    sendMessage: async (id, take, steer = false) => { sent.push({ id, steer, message: take() }); return answer },
    budgetIsOver: async () => false, showQuotaNotice: async () => false, focusComposer: () => {},
    queuePicks: () => picks,
    applyComposerDraft: (d) => { applied.push(d) },
  }
  const q = useComposerQueue(core, deps)
  const queue = (id = 'run-1') => q.queueStore.get(id)
  // A turn of the run ends (`run:done`), heard by the main window and this composer.
  const turnEnd = async (status = 'done') => {
    turnBusy.value = false
    q.queueStore.markTurnEnd('run-1', status)
    done('run-1', 'p1', status)
    await settle()
  }
  return { q, deps, sent, toasts, applied, turnBusy, currentRunId, queue, turnEnd }
}

/** Queue the composer's draft as a chip (Enter while a turn runs). */
async function queueDraft(s) {
  s.deps.followUpInput.value = 'use tabs'
  s.deps.pendingImages.value = [{ ...png, url: 'blob:x' }]
  s.deps.pendingFiles.value = [{ name: 'a.ts', path: '/repo/src/a.ts' }]
  s.q.handleQueue()
  await settle()
}

test("a chip's refused steer is the first chip again, held, and a turn end does not send it", async () => {
  const s = await setup()
  await queueDraft(s)
  const before = s.queue().items[0]
  await s.q.sendQueuedNow(before.id)
  assert.deepEqual(s.sent.map((x) => x.steer), [true])
  assert.equal(s.queue().items.length, 1)
  assert.deepEqual(s.queue().items[0], before, 'the same chip, quotes, images and files included')
  assert.equal(s.queue().hold, 'steer')
  assert.deepEqual(s.toasts, ['run.steerReturnedQueue'])

  await s.turnEnd('done')
  assert.equal(s.sent.length, 1, 'nothing goes out by itself')
  assert.equal(s.queue().hold, 'steer')
  assert.equal(s.q.queueNotice.value, 'run.queueHeldSteer')
})

test('from the composer, back into it when it is empty (its own quote cards aside)', async () => {
  const s = await setup()
  await s.q.returnMessage('run-1', message(), 'steer')
  assert.deepEqual(s.applied, [{
    text: 'use tabs', images: [png], files: [{ name: 'a.ts', path: '/repo/src/a.ts' }], quotes: [quote],
  }])
  assert.deepEqual(s.queue().items, [])
  assert.deepEqual(s.toasts, ['run.steerReturnedComposer'])
})

test('side chat chips: a queued draft takes them; a returned message brings its own back, or takes them along', async () => {
  const s = await setup()
  s.deps.draftSideChats.value = ['side-1']
  await queueDraft(s)
  assert.deepEqual(s.queue().items[0].draft.sideChats, ['side-1'])
  assert.deepEqual(s.deps.draftSideChats.value, [], 'cleared from the composer with the rest')

  // Its own chip still shows while it was sent: the composer counts as empty, the chip comes back with it.
  const back = await setup()
  back.deps.draftQuotes.value = []
  back.deps.draftSideChats.value = ['side-1']
  await back.q.returnMessage('run-1', { ...message(), quotes: [], sideChats: ['side-1'] }, 'steer')
  assert.deepEqual(back.applied.map((d) => d.sideChats), [['side-1']])

  // A new chip added meanwhile keeps the composer: the message is a chip, its own side chat leaves with it.
  const busy = await setup()
  busy.deps.draftQuotes.value = []
  busy.deps.draftSideChats.value = ['side-1', 'side-2']
  await busy.q.returnMessage('run-1', { ...message(), quotes: [], sideChats: ['side-1'] }, 'steer')
  assert.deepEqual(busy.applied, [])
  assert.deepEqual(busy.deps.draftSideChats.value, ['side-2'])
  assert.deepEqual(busy.queue().items[0].draft.sideChats, ['side-1'])
})

test('from the composer with a new draft typed meanwhile: the draft stays, the message is the first chip, held', async () => {
  const s = await setup({ draft: 'a new thought' })
  await queueDraft(s) // an older chip already waits
  s.deps.followUpInput.value = 'a new thought'
  s.deps.draftQuotes.value = [quote] // still showing while the steer was sent
  await s.q.returnMessage('run-1', message(), 'steer')
  assert.deepEqual(s.applied, [])
  assert.equal(s.deps.followUpInput.value, 'a new thought')
  assert.deepEqual(s.deps.draftQuotes.value, [], 'its quote cards left the composer with it')
  const [first, older] = s.queue().items
  assert.equal(first.draft.text, 'use tabs')
  assert.deepEqual(first.draft.quotes, [quote])
  assert.deepEqual(first.draft.files, [{ name: 'a.ts', path: '/repo/src/a.ts' }])
  assert.deepEqual(first.draft.images, [{ media_type: 'image/png', path: '/pastes/run-1/image-1.png' }], 'saved to a file')
  assert.equal(older.draft.text, 'use tabs')
  assert.equal(s.queue().hold, 'steer')
  assert.deepEqual(s.toasts, ['run.steerReturnedQueue'])
})

test('a returned steer that becomes a chip keeps the picks of that moment; a chip keeps its own (UX-172)', async () => {
  const picks = { engine: 'codex', permissionMode: 'plan' }
  const s = await setup({ draft: 'a new thought', picks })
  await s.q.returnMessage('run-1', message(), 'steer')
  assert.deepEqual(s.queue().items[0].picks, picks)
  const own = { engine: 'codex', permissionMode: 'default' }
  const item = { ...s.queue().items[0], picks: own }
  await s.q.returnMessage('run-1', message(), 'steer', item)
  assert.deepEqual(s.queue().items[0].picks, own)
})

test('switched to another session meanwhile: the first chip of the original session', async () => {
  const s = await setup()
  s.currentRunId.value = 'run-2'
  await s.q.returnMessage('run-1', message(), 'steer')
  assert.deepEqual(s.applied, [])
  assert.equal(s.queue('run-1').items[0].draft.text, 'use tabs')
  assert.equal(s.queue('run-1').hold, 'steer')
  assert.deepEqual(s.queue('run-2').items, [])
})

test('a steer whose follow-up failed comes back held as failed, with no steer notice', async () => {
  const s = await setup({ draft: 'typed meanwhile' })
  await s.q.returnMessage('run-1', message(), 'failed')
  assert.equal(s.queue().items[0].draft.text, 'use tabs')
  assert.equal(s.queue().hold, 'failed')
  assert.deepEqual(s.toasts, [])
})

// The refused steer from a composer that is not empty carries an image, so it
// is saved to a file before it lands in the queue. A turn end that marked the
// queue due meanwhile must not send the older chip ahead of it.
test('a returned steer is first and held before its images are saved: no turn end overtakes it', async () => {
  const s = await setup({ draft: 'a new thought' })
  await queueDraft(s) // an older chip already waits
  const saving = Promise.withResolvers()
  const invoke = globalThis.__invoke
  globalThis.__invoke = async (cmd, args) => (cmd === 'save_pasted_image' ? (await saving.promise, invoke(cmd, args)) : invoke(cmd, args))
  s.deps.followUpInput.value = 'a new thought'
  const returned = s.q.returnMessage('run-1', { ...message(), text: 'use spaces' }, 'steer')
  await s.turnEnd('done')
  assert.deepEqual(s.sent, [], 'the older chip did not go out')
  assert.equal(s.queue().hold, 'steer')
  saving.resolve()
  await returned
  const [first, older] = s.queue().items
  assert.equal(first.draft.text, 'use spaces')
  assert.deepEqual(first.draft.images, [{ media_type: 'image/png', path: '/pastes/run-1/image-1.png' }], 'saved to a file')
  assert.equal(older.draft.text, 'use tabs')
  assert.deepEqual(s.toasts, ['run.steerReturnedQueue'])
})

test('an image of a returned steer that cannot be saved stays inline, with the toast', async () => {
  const s = await setup({ draft: 'a new thought' })
  globalThis.__invoke = async (cmd) => { throw new Error(`no ${cmd}`) }
  await s.q.returnMessage('run-1', message(), 'steer')
  assert.deepEqual(s.queue().items[0].draft.images, [png])
  assert.equal(s.queue().hold, 'steer')
  assert.deepEqual(s.toasts, ['run.steerReturnedQueue', 'run.queueImageNotSaved'])
})
