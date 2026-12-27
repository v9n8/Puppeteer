// Remote controller: leaving a run (back to the list, or opening another run)
// drops its parsed log; its status, prompts and Codex context stay. Opening it
// again replays the log once, as a reload of a run kept open would.
// Run: node --test src/lib/__tests__/controllerRunFree.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

const src = new URL('../../', import.meta.url).href
register('data:text/javascript,' + encodeURIComponent(`
  const stubs = { '@/i18n/core': 'export const i18n = { global: { t: (key) => key } }' }
  export async function resolve(spec, ctx, next) {
    if (stubs[spec]) return { url: 'data:text/javascript,' + encodeURIComponent(stubs[spec]), shortCircuit: true }
    if (spec.startsWith('@/')) spec = ${JSON.stringify(src)} + spec.slice(2)
    if ((spec.startsWith('.') || spec.startsWith('file:')) && !/\\.([cm]?[jt]s|vue|json)$/.test(spec)) {
      return next(spec + '.ts', ctx)
    }
    return next(spec, ctx)
  }
`))
const { createRunStore } = await import('../../controller/runStore.ts')
const { parseStreamPayload } = await import('../../controller/protocol.ts')
const { applyStreamEvent, parseStreamLog } = await import('../../lib/streamEvents.ts')

const frame = (o) => {
  const payload = parseStreamPayload(o)
  assert.ok(payload, `parsed ${o.kind}`)
  return payload
}
const history = (run_id, events, done = true) =>
  frame({ kind: 'history', run_id, lines: events.map((e) => JSON.stringify(e)), done })
const stream = (run_id, event) => frame({ kind: 'stream', run_id, event })
const runRow = (id, status) => ({
  id, project_id: 'p1', project_name: 'Fixture', type: 'session', status, engine: 'claude', created_at: '2026-01-01T00:00:00Z',
})

const init = (model = 'claude-x') => ({ type: 'system', subtype: 'init', model, session_id: 's1' })
const prompt = (text) => ({ type: 'user', message: { role: 'user', content: text } })
const text = (id, t) => ({ type: 'assistant', message: { id, role: 'assistant', content: [{ type: 'text', text: t }] } })
const toolUse = (id) => ({
  type: 'assistant',
  message: { id: `msg-${id}`, role: 'assistant', content: [{ type: 'tool_use', id, name: 'Read', input: { file_path: '/fixture/a.ts' } }] },
})
const toolResult = (id, content) =>
  ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content, is_error: false }] } })
const usage = (id, input) => ({
  type: 'assistant', message: { id, role: 'assistant', content: [{ type: 'text', text: id }], usage: { input_tokens: input, output_tokens: 5 } },
})
const result = (input) => ({ type: 'result', subtype: 'success', usage: { input_tokens: input, output_tokens: 5 } })

const log = [init(), prompt('go'), toolUse('t1'), toolResult('t1', 'body'), text('m1', 'one'), result(10)]

/** The log's entries, then each live event applied as the live path does. */
function expected(events, ...live) {
  const state = parseStreamLog(events.map((e) => JSON.stringify(e)).join('\n'))
  for (const e of live) applyStreamEvent(state, e)
  return state.entries
}
const view = (store, id = 'r1') => store.state.runs[id]
/** Replay `events` into `id` in `n` batches, the last one `done`. */
function replay(store, id, events, n = 1) {
  const size = Math.ceil(events.length / n)
  for (let i = 0; i < n; i++) store.apply(history(id, events.slice(i * size, (i + 1) * size), i === n - 1))
}
function assertFreed(run) {
  assert.equal(run.entries.length, 0)
  assert.equal(run.toolIndex.size, 0)
  assert.equal(run.historyBuffer.length, 0)
  assert.equal(run.historyDone, false)
}

test('leaving a run frees its log and keeps its status, prompt and Codex context', () => {
  const store = createRunStore()
  store.apply(frame({ kind: 'run_list', runs: [runRow('r1', 'running')] }))
  store.setActiveRun('r1')
  store.beginHistory('r1')
  replay(store, 'r1', log)
  store.apply(frame({ kind: 'permission_request', run_id: 'r1', request_id: 'rq-1', tool: 'Bash', input: { command: 'ls' } }))
  assert.equal(view(store).toolIndex.size, 1)
  const status = view(store).status
  const pending = store.pendingFor('r1')
  const selection = JSON.stringify(view(store).codexContext.selection)

  store.clearActiveRun()

  assertFreed(view(store))
  assert.equal(view(store).status, status)
  assert.deepEqual(store.pendingFor('r1'), pending)
  assert.equal(JSON.stringify(view(store).codexContext.selection), selection)
  assert.equal(store.state.activeRunId, null)
})

test('opening another run frees the one left, and reopening the same run frees nothing', () => {
  const store = createRunStore()
  replay(store, 'r1', log)
  replay(store, 'r2', log)
  store.setActiveRun('r1')
  store.setActiveRun('r2')
  assertFreed(view(store, 'r1'))
  assert.deepEqual(view(store, 'r2').entries, expected(log))
  store.setActiveRun('r2')
  assert.deepEqual(view(store, 'r2').entries, expected(log))
  assert.equal(view(store, 'r2').historyDone, true)
})

test('a freed run replayed again shows its log once', () => {
  const store = createRunStore()
  store.setActiveRun('r1')
  replay(store, 'r1', log)
  store.clearActiveRun()
  store.setActiveRun('r1')
  store.beginHistory('r1')
  replay(store, 'r1', log, 3)
  assert.deepEqual(view(store).entries, expected(log))
  assert.equal(view(store).entries.filter((e) => e.kind === 'tool').length, 1)
  assert.equal(view(store).entries.filter((e) => e.kind === 'user').length, 1)
})

test('freed, then a live frame, then a replay: each entry shows once', () => {
  const store = createRunStore()
  store.setActiveRun('r1')
  replay(store, 'r1', log)
  store.clearActiveRun()
  // Still subscribed until close_run lands: a live frame the next log will hold.
  store.apply(stream('r1', text('m2', 'two')))
  store.setActiveRun('r1')
  store.beginHistory('r1')
  store.apply(stream('r1', text('m3', 'three')))
  const next = [...log, text('m2', 'two')]
  replay(store, 'r1', next, 2)
  assert.deepEqual(view(store).entries, expected(next, text('m3', 'three')))
})

/** Opens r1, takes the first batches of its replay, leaves it, then opens it again. */
function reopenMidLoad(store, cutFirst = false) {
  store.setActiveRun('r1')
  store.beginHistory('r1')
  store.apply(history('r1', log.slice(0, 3), false))
  store.clearActiveRun()
  if (cutFirst) store.apply(history('r1', log.slice(3), true))
  store.setActiveRun('r1')
  store.beginHistory('r1')
}
/** The rest of the replay cut by leaving, which the Host sends before the reopen's own. */
function cutRest(store) {
  store.apply(history('r1', log.slice(3, 4), false))
  store.apply(history('r1', log.slice(4), true))
}

test('leaving mid-load then reopening shows the log once', () => {
  for (const cutFirst of [true, false]) {
    const store = createRunStore()
    reopenMidLoad(store, cutFirst)
    if (!cutFirst) {
      cutRest(store)
      // Never the tail alone: the view waits for the reopen's replay.
      assertFreed(view(store))
    }
    replay(store, 'r1', log, 2)
    assert.deepEqual(view(store).entries, expected(log), cutFirst ? 'cut replay ended first' : 'reopened first')
  }
})

test('a replay that began after the run was left is dropped to its end on a reopen', () => {
  const store = createRunStore()
  store.setActiveRun('r1')
  store.beginHistory('r1')
  store.clearActiveRun()
  store.apply(history('r1', log.slice(0, 3), false))
  store.setActiveRun('r1')
  store.beginHistory('r1')
  store.apply(history('r1', log.slice(3), true))
  assertFreed(view(store))
  replay(store, 'r1', log, 2)
  assert.deepEqual(view(store).entries, expected(log))
})

test('a forwarder replay between the cut one and the reopen one shows the whole log', () => {
  // The Host keeps a room's requested replays in order, but a forwarder re-replay (fire, parked
  // wake) may land between two of them, never inside one.
  const store = createRunStore()
  reopenMidLoad(store)
  cutRest(store)
  assertFreed(view(store))
  replay(store, 'r1', log, 2)
  assert.deepEqual(view(store).entries, expected(log))
  replay(store, 'r1', log, 3)
  assert.deepEqual(view(store).entries, expected(log))
})

test('a live frame between the cut replay and the reopen one stays on top of the log', () => {
  const store = createRunStore()
  reopenMidLoad(store)
  // Before the cut replay ends: the reopen's log, read after it, holds this one.
  store.apply(stream('r1', text('m2', 'two')))
  cutRest(store)
  // Published after the Host read the reopen's log: only the live frame carries it.
  store.apply(stream('r1', text('m3', 'three')))
  const next = [...log, text('m2', 'two')]
  replay(store, 'r1', next, 2)
  assert.deepEqual(view(store).entries, expected(next, text('m3', 'three')))
})

test('a request answered with no replay does not drop the next one', () => {
  // open_run of a run with no log sends no history frame at all.
  const store = createRunStore()
  store.setActiveRun('r1')
  store.beginHistory('r1')
  store.clearActiveRun()
  store.setActiveRun('r1')
  store.beginHistory('r1')
  replay(store, 'r1', log, 2)
  assert.deepEqual(view(store).entries, expected(log))
})

test('a new session ends the wait for the rest of a cut replay', () => {
  const store = createRunStore()
  reopenMidLoad(store)
  store.dropCutHistory()
  store.beginHistory('r1')
  replay(store, 'r1', log, 2)
  assert.deepEqual(view(store).entries, expected(log))
})

test('a run left before its replay began stays freed when the replay comes', () => {
  const store = createRunStore()
  store.setActiveRun('r1')
  store.beginHistory('r1')
  // Opening another run leaves r1; the Host still sends r1's whole replay (close_run comes after it).
  store.setActiveRun('r2')
  replay(store, 'r1', log, 2)
  assertFreed(view(store))
})

test('a run left mid-load stays freed when the rest of its replay comes', () => {
  const store = createRunStore()
  store.setActiveRun('r1')
  store.beginHistory('r1')
  store.apply(history('r1', log.slice(0, 3), false))
  store.clearActiveRun()
  store.apply(history('r1', log.slice(3), true))
  assertFreed(view(store))
})

test('a new session forgets the replays of runs left, so a later stream folds again', () => {
  const store = createRunStore()
  store.setActiveRun('r1')
  store.beginHistory('r1')
  store.clearActiveRun()
  store.dropCutHistory()
  store.beginHistory('r1')
  replay(store, 'r1', log)
  assert.deepEqual(view(store).entries, expected(log))
})

test('a freed run reopens like a run kept open', () => {
  // A slimmed reload replays only the tail: no init, so the Claude window comes from the
  // reload's reset, not from the window the phone held before it.
  const first = [init('claude-x'), prompt('go'), usage('u1', 1200), result(1200)]
  const reload = [prompt('again'), usage('u2', 3400)]
  const stores = [createRunStore(), createRunStore()]
  for (const [i, store] of stores.entries()) {
    store.setActiveRun('r1')
    store.beginHistory('r1')
    replay(store, 'r1', first)
    if (i === 0) {
      store.clearActiveRun()
      store.setActiveRun('r1')
    }
    store.beginHistory('r1')
    // A live frame between the request and the reload's first batch.
    store.apply(stream('r1', usage('u9', 9900)))
    replay(store, 'r1', reload, 2)
  }
  const [left, kept] = stores.map((s) => view(s))
  assert.deepEqual(left.entries, kept.entries)
  assert.equal(left.model, kept.model)
  assert.equal(left.contextTokens, kept.contextTokens)
  assert.deepEqual(left.codexContext.claude, kept.codexContext.claude)
})
