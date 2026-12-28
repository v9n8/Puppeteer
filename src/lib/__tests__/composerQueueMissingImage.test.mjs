// A queued message whose saved image file is gone: an image-only one is
// dropped and the next queued message still goes out at that turn end (it
// used to wait under a wrong "not open here" notice); the toast shows once,
// when the message is really sent or dropped, not again after it went back to
// the queue.
// Loads the real useComposerQueue and queue store, imports rewritten to
// absolute paths or stubs, Tauri's invoke stubbed.
// Run: node --test src/lib/__tests__/composerQueueMissingImage.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const f = (p) => pathToFileURL(p).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'composer-queue-missing-'))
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
const settle = () => new Promise((r) => setTimeout(r, 50))

let n = 0
/** The composer queue of run-1 with a turn running; `onRead` runs while an image is read back. */
async function setup({ onRead = () => {} } = {}) {
  stored.clear()
  setActivePinia(createPinia())
  const files = new Map() // saved image path → base64
  globalThis.__invoke = async (cmd, args) => {
    if (cmd === 'save_pasted_image') {
      const p = `/pastes/${args.runId}/image-${files.size}.png`
      files.set(p, args.data)
      return p
    }
    if (cmd === 'read_file_base64') {
      onRead()
      if (!files.has(args.path)) throw new Error('No such file')
      return { media_type: 'image/png', data: files.get(args.path) }
    }
    throw new Error(`unexpected ${cmd}`)
  }
  const { useComposerQueue } = await import(`${f(composerFile)}?${n++}`)
  const { useMessageQueueStore } = await import(f(storeFile))
  const toasts = []
  const sent = []
  let done = null
  const busy = ref(true)
  const core = {
    t: (k) => k,
    toast: { error: (m) => toasts.push(m), info: (m) => toasts.push(m) },
    live: { onAnyDone: (cb) => { done = cb; return () => {} } },
    currentRunId: ref('run-1'), currentRun: ref({ engine: 'claude' }), loadedRunEngine: ref(''),
    effectiveEngine: ref('claude'), session: ref(null),
    runsStore: { refreshMeta: async () => {} }, projectId: ref('p1'),
  }
  const deps = {
    turnBusy: computed(() => busy.value), sendingFollowUp: ref(false), editingMessage: computed(() => null),
    mentionOpen: ref(false), slashOpen: ref(false), followUpInput: ref(''), pendingImages: ref([]),
    pendingFiles: ref([]), draftQuotes: ref([]), draftSideChats: ref([]),
    sendMessage: async (_id, take) => { sent.push(take()); return 'sent' },
    budgetIsOver: async () => false, showQuotaNotice: async () => false, focusComposer: () => {},
    queuePicks: () => null,
  }
  const q = useComposerQueue(core, deps)
  const queue = async (text, images = []) => {
    deps.followUpInput.value = text
    deps.pendingImages.value = images.map((img) => ({ ...img, url: 'blob:x' }))
    q.handleQueue()
    await settle()
  }
  // Every window hears `run:done`; the main window marks the queue, the composer sends.
  const turnEnd = async () => {
    busy.value = false
    done('run-1', 'p', 'done')
    useMessageQueueStore().markTurnEnd('run-1', 'done')
    await settle()
  }
  return { q, deps, files, toasts, sent, queue, turnEnd }
}

test('a dropped image-only message lets the next queued one go out at that turn end', async () => {
  const { q, files, toasts, sent, queue, turnEnd } = await setup()
  await queue('', [png])
  await queue('text B')
  files.clear() // the image file is gone
  await turnEnd()
  assert.deepEqual(sent.map((m) => m.text), ['text B'])
  assert.deepEqual(q.queuedMessages.value, [])
  assert.deepEqual(toasts, ['run.queueImageOnlyDropped'])
})

test('a message put back in the queue while its images were read toasts once, when sent', async () => {
  let deps = null
  let reads = 0
  // The first read-back races a typed send: the item goes back to the queue.
  const ctx = await setup({ onRead: () => { if (reads++ === 0) deps.sendingFollowUp.value = true } })
  deps = ctx.deps
  await ctx.queue('text stays', [png])
  ctx.files.clear()
  await ctx.turnEnd()
  assert.deepEqual(ctx.sent, [])
  assert.deepEqual(ctx.toasts, [], 'no toast while the message waits again')
  deps.sendingFollowUp.value = false
  await ctx.turnEnd()
  assert.deepEqual(ctx.sent.map((m) => [m.text, m.images.length]), [['text stays', 0]])
  assert.deepEqual(ctx.toasts, ['run.queueImageMissing'])
})

test('both toasts exist in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const run = JSON.parse(fs.readFileSync(path.join(root, `src/i18n/locales/${lang}/run.json`), 'utf8'))
    assert.ok(run.queueImageMissing, `${lang} queueImageMissing`)
    assert.ok(run.queueImageOnlyDropped, `${lang} queueImageOnlyDropped`)
  }
})
