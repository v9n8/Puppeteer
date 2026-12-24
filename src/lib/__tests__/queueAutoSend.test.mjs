// A queue whose turn ended well while no composer shows its run (UX-172): the
// main window sends the head itself, with the picks stored when it was queued.
// Part 1: the pure rules (lib/messageQueue) and the store's one-step take.
// Run: node --test src/lib/__tests__/queueAutoSend.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import {
  emptyQueue, enqueue, headPicksCheck, holdQueue, markTurnEnd, queuedOutgoing, requeue, takeBackgroundDue,
} from '../messageQueue.ts'

const picks = { engine: 'claude', permissionMode: 'acceptEdits', model: 'opus' }
const draft = (text, extra = {}) => ({ text, images: [], files: [], ...extra })

/** run-1's queue: `a` (with picks unless `legacy`) then `b`, marked due by a good turn end. */
function dueQueue({ legacy = false, engine = 'claude' } = {}) {
  let q = enqueue(emptyQueue(), 'm1', draft('a'), legacy ? null : { ...picks, engine })
  q = enqueue(q, 'm2', draft('b'), picks)
  return markTurnEnd(q, 'done')
}

test('headPicksCheck: legacy head, other engine, same engine', () => {
  assert.equal(headPicksCheck(dueQueue({ legacy: true }), 'claude'), 'legacy')
  assert.equal(headPicksCheck(dueQueue(), 'codex'), 'engine')
  assert.equal(headPicksCheck(dueQueue(), 'claude'), 'ok')
  assert.equal(headPicksCheck(emptyQueue(), 'claude'), 'legacy')
})

test('holdQueue: keeps the items, sets the hold, drops the due mark', () => {
  const q = holdQueue(dueQueue(), 'failed')
  assert.deepEqual(q.items.map((i) => i.id), ['m1', 'm2'])
  assert.equal(q.hold, 'failed')
  assert.equal('due' in q, false)
})

test('takeBackgroundDue: sends the head once, the rest wait for the next turn end', () => {
  const first = takeBackgroundDue(dueQueue(), { runEngine: 'claude', overBudget: false })
  assert.equal(first.outcome, 'send')
  assert.equal(first.send.id, 'm1')
  assert.deepEqual(first.send.picks, picks)
  assert.deepEqual(first.queue, { items: [first.queue.items[0]], hold: null })
  assert.equal(first.queue.items[0].id, 'm2')
  const again = takeBackgroundDue(first.queue, { runEngine: 'claude', overBudget: false })
  assert.equal(again.outcome, 'none', 'the due mark is spent: a second take gets nothing')
  assert.equal(again.send, null)
  assert.equal(again.queue, first.queue)
})

test('takeBackgroundDue: a legacy head is left for the composer, its due mark kept', () => {
  const q = dueQueue({ legacy: true })
  const r = takeBackgroundDue(q, { runEngine: 'claude', overBudget: false })
  assert.equal(r.outcome, 'legacy')
  assert.equal(r.send, null)
  assert.equal(r.queue, q)
  assert.equal(r.queue.due, true)
})

test('takeBackgroundDue: another engine than the stored one holds the queue failed', () => {
  const r = takeBackgroundDue(dueQueue({ engine: 'codex' }), { runEngine: 'claude', overBudget: false })
  assert.equal(r.outcome, 'engine')
  assert.equal(r.send, null)
  assert.equal(r.queue.hold, 'failed')
  assert.deepEqual(r.queue.items.map((i) => i.id), ['m1', 'm2'])
  assert.equal('due' in r.queue, false)
})

test('takeBackgroundDue: over budget holds the queue, the head stays first', () => {
  const r = takeBackgroundDue(dueQueue(), { runEngine: 'claude', overBudget: true })
  assert.equal(r.outcome, 'budget')
  assert.equal(r.send, null)
  assert.equal(r.queue.hold, 'budget')
  assert.deepEqual(r.queue.items.map((i) => i.id), ['m1', 'm2'])
})

test('takeBackgroundDue: failed / cancelled turn ends and a steer hold send nothing', () => {
  let q = enqueue(emptyQueue(), 'm1', draft('a'), picks)
  for (const status of ['failed', 'cancelled']) {
    const held = markTurnEnd(q, status)
    const r = takeBackgroundDue(held, { runEngine: 'claude', overBudget: false })
    assert.equal(r.outcome, 'none', status)
    assert.equal(r.queue, held)
  }
  const steer = markTurnEnd(requeue(q, q.items[0], 'steer'), 'done')
  assert.equal(takeBackgroundDue(steer, { runEngine: 'claude', overBudget: false }).outcome, 'none')
  assert.equal(takeBackgroundDue(q, { runEngine: 'claude', overBudget: false }).outcome, 'none', 'no turn end yet')
  q = emptyQueue()
  assert.equal(takeBackgroundDue(q, { runEngine: 'claude', overBudget: false }).outcome, 'none')
})

test('queuedOutgoing: the message to send, images read back, an unreadable one counted', async () => {
  const item = {
    id: 'm1',
    draft: draft('  hi  ', {
      images: [{ media_type: 'image/png', path: '/ok.png' }, { media_type: 'image/png', path: '/gone.png' }, { media_type: 'image/gif', data: 'GIF' }],
      files: [{ name: 'a.ts', path: '/a.ts' }],
      quotes: [{ id: 'q1', excerpt: 'x', source: { kind: 'session' } }],
    }),
  }
  const read = async (p) => { if (p === '/gone.png') throw new Error('gone'); return `B64${p}` }
  const { message, missing } = await queuedOutgoing(item, read)
  assert.equal(missing, 1)
  assert.deepEqual(message, {
    text: 'hi',
    images: [{ media_type: 'image/png', data: 'B64/ok.png' }, { media_type: 'image/gif', data: 'GIF' }],
    filePaths: ['/a.ts'],
    quotes: item.draft.quotes,
  })
  const onlyGone = await queuedOutgoing({ id: 'm2', draft: draft('', { images: [{ media_type: 'image/png', path: '/gone.png' }] }) }, read)
  assert.deepEqual(onlyGone, { message: null, missing: 1 })
})

// The store: each take reads the stored queue and writes back in one step.
const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'queue-auto-send-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const pinia = u('node_modules/pinia/dist/pinia.mjs')
const storeFile = path.join(tmp, 'messageQueue.ts')
fs.writeFileSync(storeFile, fs.readFileSync(path.join(root, 'src/stores/messageQueue.ts'), 'utf8')
  .replace("'@/lib/messageQueue'", `'${u('src/lib/messageQueue.ts')}'`)
  .replace("'@/lib/messageQueueStorage'", `'${u('src/lib/messageQueueStorage.ts')}'`)
  .replace(/^import type .*$/gm, '')
  .replace("from 'pinia'", `from '${pinia}'`)
  .replace("from 'vue'", `from '${u('node_modules/vue/index.mjs')}'`))
const stored = new Map()
globalThis.localStorage = { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => { stored.set(k, v) } }
globalThis.window ??= { addEventListener: () => {} }
const { createPinia, setActivePinia } = await import(pinia)
const { useMessageQueueStore } = await import(pathToFileURL(storeFile).href)

function freshStore() {
  stored.clear()
  setActivePinia(createPinia())
  const store = useMessageQueueStore()
  store.enqueue('run-1', draft('a'), picks)
  store.enqueue('run-1', draft('b'), picks)
  store.markTurnEnd('run-1', 'done')
  return store
}

test('store: the background take and the composer take share one due mark — one send', () => {
  const store = freshStore()
  const bg = store.takeBackgroundDue('run-1', { runEngine: 'claude', overBudget: false })
  assert.equal(bg.outcome, 'send')
  assert.equal(bg.send.draft.text, 'a')
  assert.equal(store.takeDue('run-1', false), null, 'the composer finds nothing left to send')
  assert.equal(store.takeBackgroundDue('run-1', { runEngine: 'claude', overBudget: false }).send, null)
  assert.deepEqual(store.get('run-1').items.map((i) => i.draft.text), ['b'])
  assert.match(stored.get('puppeteer.messageQueues'), /"picks"/, 'the picks are persisted')
})

test('store: a composer take first leaves the background nothing', () => {
  const store = freshStore()
  assert.equal(store.takeDue('run-1', false).draft.text, 'a')
  assert.equal(store.takeBackgroundDue('run-1', { runEngine: 'claude', overBudget: false }).outcome, 'none')
})

test('store: engine mismatch and budget are written as holds', () => {
  let store = freshStore()
  assert.equal(store.takeBackgroundDue('run-1', { runEngine: 'codex', overBudget: false }).outcome, 'engine')
  assert.equal(store.get('run-1').hold, 'failed')
  store = freshStore()
  assert.equal(store.takeBackgroundDue('run-1', { runEngine: 'claude', overBudget: true }).outcome, 'budget')
  assert.equal(store.get('run-1').hold, 'budget')
  assert.equal(store.get('run-1').items.length, 2)
})

// Part 2: the main window's background send (lib/queueAutoSend), over the real
// store, everything else stubbed.
const { createQueueAutoSend } = await import('../queueAutoSend.ts')

/**
 * run-1's queue holds `a` then `b` (with `picks` unless `legacy`), and its turn
 * just ended `status`. `owner`: whether this window writes the run's composer
 * state; `shown`: whether a composer of it shows the run.
 */
function background({
  legacy = false, owner = true, shown = false, engine = 'claude', overBudget = false, running = false,
  sendFails = null, images = [], status = 'done', engineFails = null, referenceBlocks,
} = {}) {
  stored.clear()
  setActivePinia(createPinia())
  const store = useMessageQueueStore()
  store.enqueue('run-1', draft('a', { images }), legacy ? null : picks)
  store.enqueue('run-1', draft('b'), picks)
  store.markTurnEnd('run-1', status)
  const sends = []
  const errors = []
  const view = { shown }
  const auto = createQueueAutoSend({
    queue: store,
    ownsQueue: async () => owner,
    composerShowsRun: () => view.shown,
    runEngine: async () => { if (engineFails) throw new Error(engineFails); return engine },
    budgetIsOver: async () => overBudget,
    readImage: async (p) => { if (p.includes('gone')) throw new Error('gone'); return `B64${p}` },
    isRunning: () => running,
    send: async (runId, projectId, out) => {
      sends.push({ runId, projectId, ...out })
      if (sendFails) throw new Error(sendFails)
    },
    sessionName: () => 'Fix login',
    toastError: (text) => { errors.push(text) },
    t: (key, params) => (params ? `${key} ${JSON.stringify(params)}` : key),
    referenceBlocks,
  })
  return { store, sends, errors, view, turnEnd: () => auto.turnEnded('run-1', 'p1', status) }
}
const texts = (store) => store.get('run-1').items.map((i) => i.draft.text)

test('background: no composer shows the run — the head goes out with its stored picks, once', async () => {
  const { store, sends, errors, turnEnd } = background()
  await turnEnd()
  assert.equal(sends.length, 1)
  assert.deepEqual(
    { runId: sends[0].runId, projectId: sends[0].projectId, prompt: sends[0].prompt, engine: sends[0].engine, picks: sends[0].picks },
    { runId: 'run-1', projectId: 'p1', prompt: 'a', engine: 'claude', picks },
  )
  assert.deepEqual(texts(store), ['b'], 'the next one waits for the turn this one starts')
  assert.equal(store.get('run-1').due, undefined)
  assert.deepEqual(errors, [])
  await turnEnd()
  assert.equal(sends.length, 1, 'a second call on the same turn end sends nothing')
})

test('background: the prompt is composed like the composer\'s (quotes, text, files)', async () => {
  stored.clear()
  const { store, sends, turnEnd } = background()
  store.remove('run-1', store.get('run-1').items[0].id)
  store.enqueue('run-1', draft('fix it', { files: [{ name: 'a.ts', path: '/r/a.ts' }], quotes: [{ id: 'q', kind: 'text', excerpt: 'line' }] }), picks)
  store.remove('run-1', store.get('run-1').items[0].id)
  store.markTurnEnd('run-1', 'done')
  await turnEnd()
  assert.equal(sends[0].prompt, '> line\n\nfix it\n\nrun.attachFileLabel\n- `/r/a.ts`')
  assert.deepEqual(sends[0].message.filePaths, ['/r/a.ts'])
})

test('background: reference blocks go after the text and before the files, as the composer sends them', async () => {
  stored.clear()
  const asked = []
  const { store, sends, turnEnd } = background({
    referenceBlocks: (projectId, text, runId) => { asked.push([projectId, text, runId]); return ['Referenced pull requests:\n- PR o/r#1'] },
  })
  store.remove('run-1', store.get('run-1').items[0].id)
  store.enqueue('run-1', draft('see o/r#1', { files: [{ name: 'a.ts', path: '/r/a.ts' }] }), picks)
  store.remove('run-1', store.get('run-1').items[0].id)
  store.markTurnEnd('run-1', 'done')
  await turnEnd()
  assert.deepEqual(asked, [['p1', 'see o/r#1', 'run-1']])
  assert.equal(sends[0].prompt, 'see o/r#1\n\nReferenced pull requests:\n- PR o/r#1\n\nrun.attachFileLabel\n- `/r/a.ts`')
})

test('background: the run id reaches the blocks, so a session block leaves the run itself out', async () => {
  stored.clear()
  const { store, sends, turnEnd } = background({
    referenceBlocks: (projectId, text, runId) => (runId === 'run-1' ? ['Referenced sessions — x:\n- «Other» (run id run-2)'] : []),
  })
  store.remove('run-1', store.get('run-1').items[0].id)
  store.enqueue('run-1', draft('see @session:run-2'), picks)
  store.remove('run-1', store.get('run-1').items[0].id)
  store.markTurnEnd('run-1', 'done')
  await turnEnd()
  assert.equal(sends[0].prompt, 'see @session:run-2\n\nReferenced sessions — x:\n- «Other» (run id run-2)')
})

test('background: reference blocks read asynchronously (a side chat list) still reach the prompt', async () => {
  stored.clear()
  const { store, sends, turnEnd } = background({
    referenceBlocks: async () => ['Referenced side chats:\n- «Why slow» — a side chat of this session (run id side-1).'],
  })
  store.remove('run-1', store.get('run-1').items[0].id)
  store.enqueue('run-1', draft('see @session:side-1'), picks)
  store.remove('run-1', store.get('run-1').items[0].id)
  store.markTurnEnd('run-1', 'done')
  await turnEnd()
  assert.equal(sends[0].prompt, 'see @session:side-1\n\nReferenced side chats:\n- «Why slow» — a side chat of this session (run id side-1).')
})

test('background: no reference blocks (none named, or no dep) leave the prompt as it was', async () => {
  const none = background({ referenceBlocks: () => [] })
  await none.turnEnd()
  assert.equal(none.sends[0].prompt, 'a')
  const noDep = background()
  await noDep.turnEnd()
  assert.equal(noDep.sends[0].prompt, 'a')
})

test('outgoingPrompt: quotes, text, reference blocks, then files; no blocks is the old prompt', async () => {
  const { outgoingPrompt } = await import('../outgoingPrompt.ts')
  const message = { text: 'fix it', filePaths: ['/r/a.ts'], quotes: [{ id: 'q', kind: 'text', excerpt: 'line' }] }
  assert.equal(outgoingPrompt(message, 'Files:', ['B1', 'B2']), '> line\n\nfix it\n\nB1\n\nB2\n\nFiles:\n- `/r/a.ts`')
  assert.equal(outgoingPrompt(message, 'Files:'), '> line\n\nfix it\n\nFiles:\n- `/r/a.ts`')
  assert.equal(outgoingPrompt(message, 'Files:', []), outgoingPrompt(message, 'Files:'))
  assert.equal(outgoingPrompt({ text: '', filePaths: [], quotes: [] }, 'Files:', []), '')
})

test('background: a composer that shows the run, or a pop-out that owns it, sends instead', async () => {
  for (const opts of [{ shown: true }, { owner: false }]) {
    const { store, sends, turnEnd } = background(opts)
    await turnEnd()
    assert.deepEqual(sends, [], JSON.stringify(opts))
    assert.equal(store.get('run-1').due, true, 'the mark stays for that composer')
    assert.deepEqual(texts(store), ['a', 'b'])
  }
})

test('background: a message queued before picks were stored is never sent here', async () => {
  const { store, sends, errors, turnEnd } = background({ legacy: true })
  await turnEnd()
  assert.deepEqual(sends, [])
  assert.deepEqual(errors, [])
  assert.equal(store.get('run-1').due, true, 'it goes when the user opens the session')
})

test('background: the run on another engine than stored — held failed with a toast naming the session', async () => {
  const { store, sends, errors, turnEnd } = background({ engine: 'codex' })
  await turnEnd()
  assert.deepEqual(sends, [])
  assert.equal(store.get('run-1').hold, 'failed')
  assert.deepEqual(errors, ['run.queueEngineChanged {"session":"Fix login"}'])
})

test('background: over budget — held budget, head first, no toast', async () => {
  const { store, sends, errors, turnEnd } = background({ overBudget: true })
  await turnEnd()
  assert.deepEqual(sends, [])
  assert.equal(store.get('run-1').hold, 'budget')
  assert.deepEqual(texts(store), ['a', 'b'])
  assert.deepEqual(errors, [])
})

test('background: a failed send puts it back first, held failed, with a toast naming the session', async () => {
  const { store, sends, errors, turnEnd } = background({ sendFails: 'model gone' })
  await turnEnd()
  assert.equal(sends.length, 1)
  assert.deepEqual(texts(store), ['a', 'b'])
  assert.equal(store.get('run-1').hold, 'failed')
  assert.deepEqual(errors, ['run.queueAutoSendFailed {"session":"Fix login","error":"Error: model gone"}'])
})

test('background: the run\'s engine can\'t be read — held failed, due mark spent, with a toast naming the session', async () => {
  const { store, sends, errors, turnEnd } = background({ engineFails: 'run not found' })
  await turnEnd()
  assert.deepEqual(sends, [])
  assert.deepEqual(texts(store), ['a', 'b'])
  assert.equal(store.get('run-1').hold, 'failed')
  assert.equal(store.get('run-1').due, undefined, 'a composer opened later does not send past the hold')
  assert.deepEqual(errors, ['run.queueAutoSendFailed {"session":"Fix login","error":"Error: run not found"}'])
})

test('background: failed or cancelled turn ends send nothing', async () => {
  for (const status of ['failed', 'cancelled']) {
    const { store, sends, turnEnd } = background({ status })
    await turnEnd()
    assert.deepEqual(sends, [], status)
    assert.equal(store.get('run-1').hold, status)
  }
})

test('background: another send started a turn meanwhile — the message waits for that turn', async () => {
  const { store, sends, turnEnd } = background({ running: true })
  await turnEnd()
  assert.deepEqual(sends, [])
  assert.deepEqual(texts(store), ['a', 'b'])
  assert.equal(store.get('run-1').hold, null)
  assert.equal(store.get('run-1').due, undefined)
})

test('background: only images whose files are gone — dropped with a toast, the next one goes', async () => {
  const { store, sends, errors, turnEnd } = background({ images: [{ media_type: 'image/png', path: '/gone.png' }] })
  store.edit('run-1', store.get('run-1').items[0].id, '')
  store.markTurnEnd('run-1', 'done')
  await turnEnd()
  assert.deepEqual(errors, ['run.queueImageOnlyDropped'])
  assert.deepEqual(sends.map((s) => s.prompt), ['b'])
  assert.deepEqual(texts(store), [])
})

test('background: an image left out is told once the message went', async () => {
  const { sends, errors, turnEnd } = background({ images: [{ media_type: 'image/png', path: '/ok.png' }, { media_type: 'image/png', path: '/gone.png' }] })
  await turnEnd()
  assert.deepEqual(sends[0].message.images, [{ media_type: 'image/png', data: 'B64/ok.png' }])
  assert.deepEqual(errors, ['run.queueImageMissing'])
})

test('background: the main window wires it to every run\'s turn end; the composable resumes with the stored picks', () => {
  const src = (p) => fs.readFileSync(path.join(root, p), 'utf8')
  const events = src('src/composables/useMainWindowEvents.ts')
  assert.match(events, /const autoSend = useQueueAutoSend\(\)/)
  const composable = src('src/composables/useQueueAutoSend.ts')
  assert.match(composable, /if \(!picks\) throw/)
  assert.match(composable, /resumeArgsOf\(picks, prompt\)[\s\S]*runsStore\.resumeRun\(id, a\.permissionMode, a\.model, override, a\.effort, a\.style\)/)
  assert.match(composable, /override: false, steer: false, running: false/)
})
