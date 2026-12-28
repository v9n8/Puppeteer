// A message held by the quota is sent at its reset (SE-15), composer side: the
// budget dialog's "Send at" (useQueueSchedule) and the chips (useComposerQueue).
// Loads the real composables and queue store, imports rewritten to absolute
// paths or stubs, Tauri's invoke stubbed.
// Run: node --test src/lib/__tests__/composerQueueWatch.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const f = (p) => pathToFileURL(p).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'composer-queue-watch-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const pinia = u('node_modules/pinia/dist/pinia.mjs')
const vue = u('node_modules/vue/index.mjs')
const write = (name, src) => { const p = path.join(tmp, name); fs.writeFileSync(p, src); return p }
const read = (p) => fs.readFileSync(path.join(root, p), 'utf8')

const storeFile = write('messageQueue.ts', read('src/stores/messageQueue.ts')
  .replace("'@/lib/messageQueue'", `'${u('src/lib/messageQueue.ts')}'`)
  .replace("'@/lib/messageQueueStorage'", `'${u('src/lib/messageQueueStorage.ts')}'`)
  .replace(/^import type .*$/gm, '')
  .replace("from 'pinia'", `from '${pinia}'`)
  .replace("from 'vue'", `from '${vue}'`))
const tauriStub = write('tauri.mjs', 'export const invoke = (...a) => globalThis.__invoke(...a)')
const webviewStub = write('webview.mjs', "export function getCurrentWebviewWindow() { throw new Error('no tauri') }")
const quoteStub = write('quoteAppend.mjs', "export async function composerWindowLabel() { return 'main' }")
const bgStub = write('backgroundTasks.mjs', 'export function turnJustEnded() { return false }')
const i18nStub = write('i18n.mjs', "export const useI18n = () => ({ locale: { value: 'en-GB' } })")
const confirmStub = write('confirm.mjs', 'export const useConfirm = () => ({ choose: async (o) => { globalThis.__dialogs.push(o); return globalThis.__pick } })')
const budgetStub = write('runBudget.mjs', 'export const runBudgetStatus = async (...a) => globalThis.__budget(...a)')
const selectionStub = write('sessionSelection.mjs', 'export const sameSelection = (a, b) => a === b')

// This window sends the queue (UX-210: only that window edits a chip).
const senderStub = write('useQueueSender.mjs', `import { ref } from '${vue}'\nexport const useQueueSender = () => ref(true)`)
const composerFile = write('useComposerQueue.ts', read('src/components/sessions/useComposerQueue.ts')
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
const scheduleFile = write('useQueueSchedule.ts', read('src/components/sessions/useQueueSchedule.ts')
  .replace(/^import type .*$/gm, '')
  .replace("from 'vue-i18n'", `from '${f(i18nStub)}'`)
  .replace("from '@/lib/tauri'", `from '${f(tauriStub)}'`)
  .replace("from '@/lib/messageQueue'", `from '${u('src/lib/messageQueue.ts')}'`)
  .replace("from '@/lib/limitResume'", `from '${u('src/lib/limitResume.ts')}'`)
  .replace("from '@/lib/queueWatch'", `from '${u('src/lib/queueWatch.ts')}'`)
  .replace("from '@/lib/runBudget'", `from '${f(budgetStub)}'`)
  .replace("from '@/lib/sessionSelection'", `from '${f(selectionStub)}'`)
  .replace("from '@/lib/steerReturn'", `from '${u('src/lib/steerReturn.ts')}'`)
  .replace("from '@/composables/useConfirm'", `from '${f(confirmStub)}'`)
  .replace("from '@/stores/messageQueue'", `from '${f(storeFile)}'`))

const stored = new Map()
globalThis.localStorage = { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => { stored.set(k, v) } }
globalThis.window = { addEventListener: () => {} }

const { createPinia, setActivePinia } = await import(pinia)
const { ref, computed } = await import(vue)
const warn = console.warn
console.warn = () => {}
after(() => { console.warn = warn })

const settle = () => new Promise((r) => setTimeout(r, 30))
const png = { media_type: 'image/png', data: 'iVBORw0KGgo=' }
const picks = { engine: 'claude', permissionMode: 'default' }
const inAnHour = () => new Date(Date.now() + 3_600_000).toISOString()
const plusMinute = (iso) => new Date(Date.parse(iso) + 60_000).toISOString()

let n = 0
function freshStores({ reset = inAnHour(), budget = null } = {}) {
  stored.clear()
  setActivePinia(createPinia())
  const calls = []
  globalThis.__dialogs = []
  globalThis.__pick = 'confirm'
  globalThis.__budget = async () => budget
  globalThis.__invoke = async (cmd, args) => {
    calls.push([cmd, args])
    if (cmd === 'get_limit_resume') return { reset_at: reset, resume_at: null }
    if (cmd === 'cancel_limit_resume') return null
    if (cmd === 'save_pasted_image') return `/pastes/${args.runId}/image.png`
    throw new Error(`unexpected ${cmd}`)
  }
  return calls
}

async function scheduler({ status = 'done' } = {}) {
  const { useQueueSchedule } = await import(`${f(scheduleFile)}?${n++}`)
  const selection = ref({ runId: 'run-1' })
  const core = {
    t: (k) => k, toast: { error: () => {} }, currentRunId: ref('run-1'), currentStatus: ref(status),
    projectId: ref('p1'), selection,
  }
  const kept = { id: 'q-other', kind: 'text', excerpt: 'stays' }
  const sentQuote = { id: 'q1', kind: 'text', excerpt: 'goes' }
  const draftQuotes = ref([sentQuote, kept])
  const draftSideChats = ref(['side-sent', 'side-kept'])
  let taken = 0
  const take = () => {
    taken++
    return { text: 'fix it later', images: [png], filePaths: ['/repo/a.ts'], quotes: [sentQuote], sideChats: ['side-sent'] }
  }
  const { offerSchedule } = useQueueSchedule(core, { picksNow: () => picks }, draftQuotes, draftSideChats)
  return { offerSchedule, take, draftQuotes, draftSideChats, kept, selection, taken: () => taken }
}

test('Send at keeps the whole message as one held chip with its time; nothing is sent', async () => {
  const reset = inAnHour()
  const calls = freshStores({ reset })
  const s = await scheduler()
  const result = await s.offerSchedule('claude', 'Over 95% of the week.', s.take)
  await settle()
  assert.equal(result, null) // nothing to send now
  const [dialog] = globalThis.__dialogs
  assert.equal(dialog.confirmLabel, 'queueWatch.sendAt')
  assert.equal(dialog.altLabel, 'queueWatch.sendNow')
  assert.match(dialog.message, /^Over 95% of the week\.\nqueueWatch\.dialogHint$/)
  const { useMessageQueueStore } = await import(f(storeFile))
  const q = useMessageQueueStore().get('run-1')
  assert.equal(q.hold, 'budget')
  assert.equal(q.items.length, 1)
  const [chip] = q.items
  assert.deepEqual(chip.watch, { at: plusMinute(reset) })
  assert.deepEqual(chip.picks, picks)
  assert.equal(chip.draft.text, 'fix it later')
  assert.deepEqual(chip.draft.files, [{ name: 'a.ts', path: '/repo/a.ts' }])
  assert.deepEqual(chip.draft.quotes.map((x) => x.id), ['q1'])
  assert.deepEqual(chip.draft.sideChats, ['side-sent'])
  assert.deepEqual(chip.draft.images, [{ media_type: 'image/png', path: '/pastes/run-1/image.png' }])
  // Its quote card and side chat chip left the composer; the TR-06 arm of the run is cancelled.
  assert.deepEqual(s.draftQuotes.value, [s.kept])
  assert.deepEqual(s.draftSideChats.value, ['side-kept'])
  assert.ok(calls.some(([cmd, args]) => cmd === 'cancel_limit_resume' && args.runId === 'run-1'))
})

test('Send now is the override; Cancel declines and keeps the draft', async () => {
  freshStores()
  const s = await scheduler()
  globalThis.__pick = 'alt'
  assert.equal(await s.offerSchedule('claude', null, s.take), true)
  globalThis.__pick = null
  assert.equal(await s.offerSchedule('claude', null, s.take), null)
  assert.equal(s.taken(), 0)
  const { useMessageQueueStore } = await import(f(storeFile))
  assert.deepEqual(useMessageQueueStore().get('run-1').items, [])
})

test('no reset known, or a fetched session: the old two-button dialog', async () => {
  freshStores({ reset: null, budget: { is_over: true, reset: null } })
  const s = await scheduler()
  assert.equal(await s.offerSchedule('codex', null, s.take), undefined)
  freshStores()
  const fetched = await scheduler({ status: 'fetched' })
  assert.equal(await fetched.offerSchedule('claude', null, fetched.take), undefined)
  assert.deepEqual(globalThis.__dialogs, [])
})

test('a queue waiting for the user (a returned steer, a failed send): the old two-button dialog', async () => {
  const { useMessageQueueStore } = await import(f(storeFile))
  for (const hold of ['steer', 'failed', 'cancelled']) {
    freshStores()
    const s = await scheduler()
    useMessageQueueStore().requeue('run-1', { id: 'a', draft: { text: 'a', images: [], files: [], quotes: [] }, picks }, hold)
    assert.equal(await s.offerSchedule('claude', null, s.take), undefined, hold)
    assert.equal(s.taken(), 0)
    assert.deepEqual(useMessageQueueStore().get('run-1').items.map((i) => i.id), ['a'])
  }
  assert.deepEqual(globalThis.__dialogs, [])
})

test('the snapshot reset of the run\'s engine is used when no turn was blocked (Codex)', async () => {
  const reset = inAnHour()
  freshStores({ reset: null, budget: null })
  const asked = []
  globalThis.__budget = async (engine, runId) => { asked.push([engine, runId]); return { is_over: true, reset } }
  const s = await scheduler()
  await s.offerSchedule('codex', null, s.take)
  assert.deepEqual(asked, [['codex', 'run-1']])
  assert.match(globalThis.__dialogs[0].message, /^queueWatch\.dialogMessage\n/)
})

test('another session shown while the dialog was open: nothing is kept or taken', async () => {
  freshStores()
  const s = await scheduler()
  globalThis.__pick = 'confirm'
  const pending = s.offerSchedule('claude', null, s.take)
  s.selection.value = { runId: 'run-2' }
  assert.equal(await pending, null)
  assert.equal(s.taken(), 0)
})

test('the queue came to wait for the user while the dialog was open: nothing is kept or taken', async () => {
  const { useMessageQueueStore } = await import(f(storeFile))
  freshStores()
  const s = await scheduler()
  globalThis.__pick = 'confirm'
  const pending = s.offerSchedule('claude', null, s.take)
  useMessageQueueStore().requeue('run-1', { id: 'a', draft: { text: 'a', images: [], files: [], quotes: [] }, picks }, 'failed')
  assert.equal(await pending, null)
  assert.equal(s.taken(), 0)
  const q = useMessageQueueStore().get('run-1')
  assert.equal(q.hold, 'failed')
  assert.deepEqual(q.items.map((i) => [i.id, i.watch]), [['a', undefined]])
})

test('the follow-up preflight offers it; the old confirm stays for an unknown reset', () => {
  const notice = read('src/components/sessions/useQuotaNotice.ts')
  assert.match(notice, /take \? await offerSchedule\(engine, over, take\) : undefined/)
  assert.match(notice, /confirmLabel: t\('run\.continue'\)/)
  const composer = read('src/components/sessions/useRunComposer.ts')
  assert.match(composer, /sendMessage\(id, take, steer, undefined, !steer\)/)
  assert.match(composer, /preflightBudget\(runEngine, schedule && take\)/)
})

// ── The chips (useComposerQueue) ────────────────────────────────────────────
async function composer({ over = true, watch = { at: inAnHour() }, hold = 'budget', behind = null } = {}) {
  freshStores()
  const { useMessageQueueStore } = await import(f(storeFile))
  const store = useMessageQueueStore()
  if (behind) store.requeue('run-1', { id: 'b', draft: { text: 'second', images: [], files: [], quotes: [] }, picks, watch: behind }, hold)
  store.requeue('run-1', { id: 'a', draft: { text: 'first', images: [], files: [], quotes: [] }, picks, ...(watch ? { watch } : {}) }, hold)
  if (!behind) store.enqueue('run-1', { text: 'second', images: [], files: [], quotes: [] }, picks)
  const { useComposerQueue } = await import(`${f(composerFile)}?${n++}`)
  const sent = [], notices = []
  let onDone = null
  const budgetOver = ref(over)
  const core = {
    t: (k, p) => (p?.time ? `${k}@${p.time}` : k), toast: { error: () => {}, info: () => {} },
    live: { onAnyDone: (cb) => { onDone = cb; return () => {} } },
    features: { isOn: () => false },
    currentRunId: ref('run-1'), currentRun: ref({ engine: 'claude', claude_account_id: 'acc-1' }), loadedRunEngine: ref(''),
    effectiveEngine: ref('claude'), session: ref(null), runsStore: { refreshMeta: async () => {} }, projectId: ref('p1'),
  }
  const deps = {
    turnBusy: computed(() => false), sendingFollowUp: ref(false), editingMessage: computed(() => null),
    mentionOpen: ref(false), slashOpen: ref(false), followUpInput: ref(''), pendingImages: ref([]), pendingFiles: ref([]),
    draftQuotes: ref([]), draftSideChats: ref([]),
    sendMessage: async (...a) => { sent.push(a); return 'sent' },
    budgetIsOver: async () => budgetOver.value,
    showQuotaNotice: async (engine, runId, info) => { notices.push(info); return false },
    focusComposer: () => {}, queuePicks: () => picks, openForSlash: () => {}, applyComposerDraft: () => {},
  }
  const q = useComposerQueue(core, deps)
  await settle()
  return { q, sent, notices, core, budgetOver, done: (status) => onDone('run-1', 'p1', status) }
}

test('a scheduled chip says when it goes; the notice says the first goes by itself', async () => {
  const { q, sent } = await composer()
  const [first, second] = q.queuedMessages.value
  assert.match(first.watchLabel, /^queueWatch\.chipAt@(?:.+, )?\d\d:\d\d$/)
  assert.equal(first.watched, true)
  assert.equal(first.sendNowStrong, false)
  assert.equal(second.watchLabel, '')
  assert.match(q.queueNotice.value, /^queueWatch\.heldNotice@/)
  assert.deepEqual(sent, [])
})

test('a time behind a head that will not go by itself is not shown: it cannot fire', async () => {
  const { q } = await composer({ watch: { at: null, off: 'over' }, behind: { at: inAnHour() } })
  const second = q.queuedMessages.value[1]
  assert.equal(second.watchLabel, '')
  assert.equal(second.watched, false)
  const both = await composer({ behind: { at: inAnHour() } })
  assert.match(both.q.queuedMessages.value[1].watchLabel, /^queueWatch\.chipAt@/)
})

test('a scheduled head held for the user (steer, failed, cancelled) shows no time: it cannot fire', async () => {
  for (const hold of ['steer', 'failed', 'cancelled']) {
    const { q } = await composer({ hold, over: false })
    const [first] = q.queuedMessages.value
    assert.equal(first.watchLabel, '', hold)
    assert.equal(first.watched, false, hold)
    assert.equal(first.sendNowStrong, false, hold)
  }
})

test('no reset known: the head reads unknown and the old held notice stays', async () => {
  const { q } = await composer({ watch: { at: null, off: 'unknown' } })
  assert.equal(q.queuedMessages.value[0].watchLabel, 'queueWatch.unknown')
  assert.equal(q.queuedMessages.value[0].watched, false)
  assert.equal(q.queueNotice.value, 'run.queueHeldBudget')
  const plain = await composer({ watch: null })
  assert.equal(plain.q.queuedMessages.value[0].watchLabel, '')
})

test('switched to an account with quota: Send now comes first, nothing is sent by itself', async () => {
  const { q, sent, core, budgetOver } = await composer({ over: false })
  assert.equal(q.queuedMessages.value[0].sendNowStrong, true)
  assert.equal(q.queueNotice.value, 'queueWatch.quotaBack')
  budgetOver.value = true
  core.currentRun.value = { engine: 'claude', claude_account_id: 'acc-2' }
  await settle()
  assert.equal(q.queuedMessages.value[0].sendNowStrong, false)
  assert.deepEqual(sent, [])
})

test('a run with a schedule gets no "Continue at" offer from the quota notice', async () => {
  const watched = await composer()
  watched.done('done')
  await settle()
  assert.deepEqual(watched.notices, [null])
  const plain = await composer({ watch: null })
  plain.done('done')
  await settle()
  assert.equal(plain.notices.length, 1)
  assert.ok(plain.notices[0]?.reset_at)
})
