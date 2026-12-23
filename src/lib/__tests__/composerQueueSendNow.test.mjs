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
const bgStub = write('backgroundTasks.mjs', 'export function turnJustEnded() { return false }')
const composerFile = write('useComposerQueue.ts', fs.readFileSync(path.join(root, 'src/components/sessions/useComposerQueue.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from 'vue'", `from '${vue}'`)
  .replace("from '@tauri-apps/api/webviewWindow'", `from '${f(webviewStub)}'`)
  .replace("from '@/lib/tauri'", `from '${f(tauriStub)}'`)
  .replace("from '@/lib/quoteAppend'", `from '${f(quoteStub)}'`)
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

const { createPinia, setActivePinia } = await import(pinia)
const { ref, computed } = await import(vue)
const warn = console.warn
console.warn = () => {}
after(() => { console.warn = warn })

const png = { media_type: 'image/png', data: 'iVBORw0KGgo=' }
const quote = { id: 'q1', kind: 'text', excerpt: 'quoted line' }
const settle = () => new Promise((r) => setTimeout(r, 50))

let n = 0
/** The composer queue of run-1 with one queued message; `busy` = a turn is running. */
async function setup({ busy = true, steerOn = true, picks = null } = {}) {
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
  const turnBusy = ref(busy)
  const core = {
    t: (k) => k,
    toast: { error: () => {}, info: () => {} },
    live: { onAnyDone: () => () => {} },
    features: { isOn: (id) => id === 'sessions.steer' && steerOn },
    currentRunId: ref('run-1'), currentRun: ref({ engine: 'claude' }), loadedRunEngine: ref(''),
    effectiveEngine: ref('claude'), session: ref(null),
    runsStore: { refreshMeta: async () => {} }, projectId: ref('p1'),
  }
  const deps = {
    turnBusy: computed(() => turnBusy.value), sendingFollowUp: ref(false), editingMessage: computed(() => null),
    mentionOpen: ref(false), slashOpen: ref(false), followUpInput: ref('fix the test'),
    pendingImages: ref([{ ...png, url: 'blob:x' }]), pendingFiles: ref([{ name: 'a.ts', path: '/repo/a.ts' }]),
    draftQuotes: ref([quote]),
    sendMessage: async (id, take, steer = false, sentWith) => { sent.push({ id, steer, message: take(), picks: sentWith }); return 'sent' },
    budgetIsOver: async () => false, showQuotaNotice: async () => false, focusComposer: () => {},
    queuePicks: () => picks,
  }
  const q = useComposerQueue(core, deps)
  q.handleQueue()
  await settle()
  return { q, sent }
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

test('Send now goes with the stored picks; queued for another engine, with the composer\'s (UX-172)', async () => {
  const same = { engine: 'claude', permissionMode: 'plan' }
  const kept = await setup({ busy: false, picks: same })
  await sendNow(kept.q)
  assert.deepEqual(kept.sent.map((s) => s.picks), [same])
  const other = await setup({ busy: false, picks: { engine: 'codex', permissionMode: 'plan' } })
  await sendNow(other.q)
  assert.deepEqual(other.sent.map((s) => s.picks), [undefined])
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
