// UX-179: a message keeps the model and effort it was queued with, and a steer
// cannot change the running turn's. So while a turn runs, a chip (or the
// composer) whose picks differ from that turn is held: Send now and Steer
// queue it for the turn end instead of steering. The run row names the turn's
// model and effort; it is read again once a turn runs.
// Loads the real useComposerQueue and queue store, imports rewritten to
// absolute paths or stubs, Tauri's invoke stubbed.
// Run: node --test src/lib/__tests__/composerQueueSteerPicks.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const f = (p) => pathToFileURL(p).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'composer-queue-steer-picks-'))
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
const { ref, computed, nextTick } = await import(vue)
const warn = console.warn
console.warn = () => {}
after(() => { console.warn = warn })

const png = { media_type: 'image/png', data: 'iVBORw0KGgo=' }
const settle = () => new Promise((r) => setTimeout(r, 50))
const opusHigh = { engine: 'claude', permissionMode: 'default', model: 'claude-opus-4-5', effort: 'high' }
const sonnetHigh = { engine: 'claude', permissionMode: 'default', model: 'claude-sonnet-4-5', effort: 'high' }
const opusLow = { ...opusHigh, effort: 'low' }

let n = 0
/** The composer of run-1; the running turn is on opus / high unless `turn` says otherwise. */
async function setup({ busy = true, steerOn = true, sending = false, turn = { model: 'claude-opus-4-5', effort: 'high' } } = {}) {
  stored.clear()
  setActivePinia(createPinia())
  const files = new Map() // saved image path → base64
  const hooks = { onRead: () => {} }
  globalThis.__invoke = async (cmd, args) => {
    if (cmd === 'save_pasted_image') {
      const p = `/pastes/${args.runId}/image-${files.size}.png`
      files.set(p, args.data)
      return p
    }
    if (cmd === 'read_file_base64') { hooks.onRead(); return { media_type: 'image/png', data: files.get(args.path) } }
    throw new Error(`unexpected ${cmd}`)
  }
  const { useComposerQueue } = await import(`${f(composerFile)}?${n++}`)
  const { useMessageQueueStore } = await import(f(storeFile))
  const sent = []
  const toasts = []
  const refreshed = []
  const turnBusy = ref(busy)
  const currentRun = ref({ engine: 'claude', ...turn })
  const core = {
    t: (k) => k,
    toast: { error: (m) => toasts.push(m), info: (m) => toasts.push(m) },
    live: { onAnyDone: () => () => {} },
    features: { isOn: (id) => id === 'sessions.steer' && steerOn },
    currentRunId: ref('run-1'), currentRun, loadedRunEngine: ref(''),
    effectiveEngine: ref('claude'), session: ref(null),
    runsStore: { refreshMeta: async (pid) => { refreshed.push(pid) } }, projectId: ref('p1'),
  }
  const composer = ref(opusHigh) // the composer's picks now
  const deps = {
    turnBusy: computed(() => turnBusy.value), sendingFollowUp: ref(sending), editingMessage: computed(() => null),
    mentionOpen: ref(false), slashOpen: ref(false), followUpInput: ref(''),
    pendingImages: ref([]), pendingFiles: ref([]), draftQuotes: ref([]), draftSideChats: ref([]),
    sendMessage: async (id, take, steer = false, sentWith) => { sent.push({ id, steer, text: take().text, picks: sentWith }); return 'sent' },
    budgetIsOver: async () => false, showQuotaNotice: async () => false, focusComposer: () => {},
    queuePicks: () => composer.value,
  }
  const q = useComposerQueue(core, deps)
  /** Queue `text` with the given composer picks (and an image when asked). */
  async function queue(text, picks, { image = false } = {}) {
    composer.value = picks
    deps.followUpInput.value = text
    if (image) deps.pendingImages.value = [{ ...png, url: 'blob:x' }]
    q.handleQueue()
    await settle()
  }
  const items = () => useMessageQueueStore().get('run-1').items
  return { q, deps, sent, toasts, refreshed, turnBusy, currentRun, composer, queue, items, hooks }
}

test('Queue reads the picks when pressed: a later change does not alter the queued message', async () => {
  const s = await setup()
  s.composer.value = sonnetHigh
  s.deps.followUpInput.value = 'on sonnet'
  s.deps.pendingImages.value = [{ ...png, url: 'blob:x' }]
  s.q.handleQueue()
  s.composer.value = opusLow // changed while its image still saves
  await settle()
  assert.deepEqual(s.items().map((i) => i.picks), [sonnetHigh])
})

test('Send now on a chip whose model differs from the running turn sends nothing and keeps it in place', async () => {
  const s = await setup()
  await s.queue('first', opusHigh)
  await s.queue('second', sonnetHigh)
  await s.q.sendQueuedNow(s.q.queuedMessages.value[1].id)
  assert.deepEqual(s.sent, [])
  assert.deepEqual(s.items().map((i) => i.draft.text), ['first', 'second'])
  assert.deepEqual(s.toasts, ['run.queuedHeldPicks'])
})

test('Send now on a chip whose effort differs is held too, with Steer off as well', async () => {
  for (const steerOn of [true, false]) {
    const s = await setup({ steerOn })
    await s.queue('low effort', opusLow)
    await s.q.sendQueuedNow(s.q.queuedMessages.value[0].id)
    assert.deepEqual(s.sent, [], `steer ${steerOn}`)
    assert.equal(s.items().length, 1, `steer ${steerOn}`)
  }
})

test('Send now on a chip that fits the running turn, or a legacy one without picks, steers as before', async () => {
  for (const picks of [opusHigh, null]) {
    const s = await setup()
    await s.queue('fits', picks)
    await s.q.sendQueuedNow(s.q.queuedMessages.value[0].id)
    assert.deepEqual(s.sent.map((m) => m.steer), [true], String(picks?.model))
    assert.equal(s.items().length, 0)
  }
})

test('Send now with no turn running sends with the chip\'s own picks', async () => {
  const s = await setup({ busy: false })
  await s.queue('on sonnet', sonnetHigh)
  await s.q.sendQueuedNow(s.q.queuedMessages.value[0].id)
  assert.deepEqual(s.sent.map((m) => [m.steer, m.picks]), [[false, sonnetHigh]])
})

test('a chip that stops fitting while its images are read goes back to the queue', async () => {
  const s = await setup()
  await s.queue('with image', opusHigh, { image: true })
  s.hooks.onRead = () => { s.currentRun.value = { engine: 'claude', model: 'claude-sonnet-4-5', effort: 'high' } }
  await s.q.sendQueuedNow(s.q.queuedMessages.value[0].id)
  assert.deepEqual(s.sent, [])
  assert.deepEqual(s.items().map((i) => i.draft.text), ['with image'])
  assert.deepEqual(s.toasts, ['run.queuedHeldPicks'])
})

test('a chip shows its model and effort, and whether Send now is held', async () => {
  const s = await setup()
  await s.queue('fits', opusHigh)
  await s.queue('other model', sonnetHigh)
  await s.queue('legacy', null)
  assert.deepEqual(s.q.queuedMessages.value.map((m) => [m.picksLabel, m.sendNowHeld]), [
    ['opus-4-5 · settings.ai.effort.high', false],
    ['sonnet-4-5 · settings.ai.effort.high', true],
    ['', false],
  ])
  s.turnBusy.value = false
  assert.deepEqual(s.q.queuedMessages.value.map((m) => m.sendNowHeld), [false, false, false])
})

test('the composer\'s Steer is held only in a running turn with other picks', async () => {
  const s = await setup()
  assert.equal(s.q.composerSteerHeld?.value, false)
  s.composer.value = sonnetHigh
  assert.equal(s.q.composerSteerHeld?.value, true)
  s.turnBusy.value = false
  assert.equal(s.q.composerSteerHeld?.value, false)
})

test('a held Steer queues the draft with the current picks and says so', async () => {
  const s = await setup()
  s.composer.value = opusLow
  s.deps.followUpInput.value = 'steer me'
  assert.equal(s.q.queueUnfitSteer?.(), true)
  await settle()
  assert.deepEqual(s.items().map((i) => [i.draft.text, i.picks]), [['steer me', opusLow]])
  assert.equal(s.deps.followUpInput.value, '')
  assert.deepEqual(s.toasts, ['run.steerHeldQueued'])
})

test('a Steer that fits is not taken over by the queue', async () => {
  const s = await setup()
  s.deps.followUpInput.value = 'steer me'
  assert.equal(s.q.queueUnfitSteer?.(), false)
  assert.equal(s.deps.followUpInput.value, 'steer me')
  assert.equal(s.items().length, 0)
})

test('the run row is read again once a turn runs and no send of this composer is starting it', async () => {
  const s = await setup({ busy: false })
  assert.deepEqual(s.refreshed, [])
  s.deps.sendingFollowUp.value = true
  s.turnBusy.value = true // resume() flips the status before resume_run writes the row
  await nextTick()
  assert.deepEqual(s.refreshed, [])
  s.deps.sendingFollowUp.value = false
  await nextTick()
  assert.deepEqual(s.refreshed, ['p1'])
})

test('the run row is read again when the composer opens on a running turn', async () => {
  const s = await setup()
  assert.deepEqual(s.refreshed, ['p1'])
})
