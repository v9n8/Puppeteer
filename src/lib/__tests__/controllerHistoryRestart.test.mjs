// Remote controller: a history replay cut by a lost connection (no `done`) is
// dropped when the next E2E session starts, so the next replay of that run,
// which starts again from the log's first line, shows its log once, for Claude
// and Codex runs. A second request on the same connection still lets the first
// replay finish. Hand-built fixtures only.
// Run: node --test src/lib/__tests__/controllerHistoryRestart.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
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

const init = { type: 'system', subtype: 'init', model: 'claude-x', session_id: 's1' }
const slashInit = (...names) => ({ type: 'system', subtype: 'init', model: 'claude-x', slash_commands: names })
const prompt = (text) => ({ type: 'user', message: { role: 'user', content: text } })
const text = (id, t, usage) =>
  ({ type: 'assistant', message: { id, role: 'assistant', content: [{ type: 'text', text: t }], ...(usage ? { usage } : {}) } })
const toolUse = (id, mid = `msg-${id}`) => ({
  type: 'assistant',
  message: { ...(mid ? { id: mid } : {}), role: 'assistant', content: [{ type: 'tool_use', id, name: 'Read', input: { file_path: '/fixture/a.ts' } }] },
})
const toolResult = (id, content) =>
  ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content, is_error: false }] } })
const result = (input) => ({ type: 'result', subtype: 'success', usage: { input_tokens: input, output_tokens: 5 } })
const codexInit = { type: 'system', subtype: 'init', session_id: 'th1', model: 'gpt-fixture' }
const codexRun = (id) =>
  frame({ kind: 'run_list', runs: [{ id, project_id: 'p1', project_name: 'Fixture', type: 'session', status: 'running', engine: 'codex', created_at: '2026-01-01T00:00:00Z' }] })

/** The log's entries, then each live event applied as the live path does. */
function expected(log, ...live) {
  const state = parseStreamLog(log.map((e) => JSON.stringify(e)).join('\n'))
  for (const e of live) applyStreamEvent(state, e)
  return state.entries
}
/** The Host's replay of `log` in `parts` batches, only the last one marked `done`. */
function replay(store, runId, log, parts) {
  const size = Math.ceil(log.length / parts)
  for (let i = 0; i < parts; i++) store.apply(history(runId, log.slice(i * size, (i + 1) * size), i === parts - 1))
}
/** The connection dropped and a new session started: what the hook and the new gate request do. */
function cut(store, runId) {
  store.dropCutHistory()
  if (runId) store.beginHistory(runId)
}
const entries = (store, runId = 'r1') => store.state.runs[runId].entries
const kinds = (store, kind, runId = 'r1') => entries(store, runId).filter((e) => e.kind === kind).length

const claudeLog = [init, prompt('go'), text('m1', 'one'), text('m2', 'two'), toolUse('T1'), toolResult('T1', 'body'), text('m3', 'three'), result(10), text('m4', 'four')]

for (const reload of [false, true]) {
  test(`Claude: a replay cut after its first batch shows the next replay's log once (${reload ? 'reload of a complete run' : 'first load'})`, () => {
    const store = createRunStore()
    if (reload) {
      store.apply(history('r1', claudeLog.slice(0, 3)))
      store.beginHistory('r1')
    }
    store.apply(history('r1', claudeLog.slice(0, 3), false))
    cut(store, 'r1')
    const kept = [...store.state.runs.r1.historyBuffer]
    assert.equal(store.state.runs.r1.historyDone, false, 'the next batch takes the first-batch path')
    replay(store, 'r1', claudeLog, 3)
    assert.deepEqual(entries(store), expected(claudeLog))
    assert.equal(kinds(store, 'user'), 1, 'the prompt shows once')
    assert.deepEqual(kept, [], 'the cut batches are dropped')
  })
}

test('Codex: a replay cut after its first batch shows the next replay\'s log once', () => {
  const store = createRunStore()
  store.apply(codexRun('r1'))
  const log = [codexInit, prompt('go'), text('codex-a', 'first'), toolUse('call_1', null), toolResult('call_1', 'a\nb'), text('codex-b', 'second')]
  store.apply(history('r1', log.slice(0, 2), false))
  cut(store, 'r1')
  replay(store, 'r1', log, 3)
  assert.deepEqual(entries(store), expected(log))
  assert.equal(entries(store).filter((e) => e.kind === 'tool').length, 1, 'one tool card')
  assert.equal(kinds(store, 'user'), 1, 'the prompt shows once')
})

test('a run cut while another was on screen shows its log once when opened later', () => {
  const store = createRunStore()
  const log2 = [init, prompt('other'), text('n1', 'reply')]
  store.apply(history('r2', log2))
  store.apply(history('r1', claudeLog.slice(0, 3), false))
  store.setActiveRun('r2')
  cut(store, 'r2')
  replay(store, 'r2', log2, 2)
  assert.deepEqual(entries(store, 'r2'), expected(log2))
  store.setActiveRun('r1')
  store.beginHistory('r1')
  replay(store, 'r1', claudeLog, 2)
  assert.deepEqual(entries(store), expected(claudeLog))
  assert.equal(kinds(store, 'user'), 1)
})

test('a second request on the same connection lets the first replay finish, then the second replaces it', () => {
  const store = createRunStore()
  store.apply(history('r1', claudeLog.slice(0, 3), false))
  // A gap backfill or a second tap: no new session, so nothing is dropped.
  store.beginHistory('r1')
  store.apply(history('r1', claudeLog.slice(3, 6), false))
  store.apply(history('r1', claudeLog.slice(6)))
  assert.deepEqual(entries(store), expected(claudeLog), 'the first replay folds in full, not its tail')
  const logB = [...claudeLog, prompt('again'), text('m5', 'five')]
  replay(store, 'r1', logB, 2)
  assert.deepEqual(entries(store), expected(logB))
  assert.equal(kinds(store, 'user'), 2)
})

test('a run whose history is complete keeps its transcript and metrics until the next replay starts', () => {
  const store = createRunStore()
  const usage = { input_tokens: 100, output_tokens: 5, cache_read_input_tokens: 400 }
  store.apply(history('r1', [init, prompt('go'), text('m1', 'one', usage), result(10)]))
  const run = store.state.runs.r1
  const before = { entries: run.entries, usage: run.usage, contextTokens: run.contextTokens, model: run.model }
  assert.ok(before.contextTokens > 0 && before.usage && before.entries.length > 0, 'fixture has metrics')
  cut(store)
  assert.equal(run.historyDone, true)
  assert.equal(run.entries, before.entries)
  assert.deepEqual({ entries: run.entries, usage: run.usage, contextTokens: run.contextTokens, model: run.model }, before)
  store.beginHistory('r1')
  store.apply(history('r1', [init, prompt('go')], false))
  assert.deepEqual(run.entries, [], 'the next replay\'s first batch resets it')
})

test('after a cut, a live event from the new request on that the log lacks shows once after it', () => {
  const store = createRunStore()
  store.apply(history('r1', claudeLog.slice(0, 3), false))
  cut(store, 'r1')
  store.apply(stream('r1', text('m9', 'late')))
  store.apply(stream('r1', text('m2', 'two')))
  replay(store, 'r1', claudeLog, 2)
  // m2 is in the log: only m9 comes after it.
  assert.deepEqual(entries(store), expected(claudeLog, text('m9', 'late')))
})

test('a live event kept by the cut request is not put after the next replay\'s log', () => {
  const store = createRunStore()
  store.apply(history('r1', claudeLog.slice(0, 3), false))
  store.apply(stream('r1', text('m0', 'old')))
  cut(store, 'r1')
  // The new window starts later: its front no longer holds the old event.
  const log = claudeLog.slice(4)
  replay(store, 'r1', log, 2)
  assert.deepEqual(entries(store), expected(log))
})

test('after a cut, the next replay\'s list wins over one set live on the lost connection', () => {
  const store = createRunStore()
  store.apply(history('r1', [slashInit('a'), prompt('go')], false))
  store.apply(stream('r1', slashInit('live')))
  cut(store, 'r1')
  replay(store, 'r1', [slashInit('a'), prompt('go'), text('m1', 'one'), slashInit('c')], 2)
  assert.deepEqual(store.state.runs.r1.slashCommands?.map((c) => c.name), ['c'])
})

test('a new session drops cut replays before its gate request goes out', () => {
  const conn = readFileSync(new URL('../../controller/connection.ts', import.meta.url), 'utf8')
  assert.match(conn, /\n {2}onNewSession: \(\(\) => void\) \| null = null\n/)
  assert.equal(conn.split('this.session = deriveWireSession(').length, 2, 'one place derives a session')
  const fn = conn.slice(conn.indexOf('private deriveAndAuthenticate('))
  const body = fn.slice(0, fn.indexOf('\n  }\n'))
  assert.match(body, /\n {6}this\.session = deriveWireSession\(/)
  // Whole lines at the function's own indent, after the try/catch: never conditional, never in the catch.
  assert.match(body, /\n {4}\}\n(?: {4}\/\/[^\n]*\n)* {4}this\.onNewSession\?\.\(\)\n {4}this\.sendGateFrame\(\)$/)
  assert.equal(body.split('this.onNewSession').length, 2, 'one call')
  const app = readFileSync(new URL('../../controller/App.vue', import.meta.url), 'utf8')
  const start = app.slice(app.indexOf('function startConnection('))
  const wire = start.match(/\n {2}c\.onNewSession = \(\) => store\.dropCutHistory\(\)\n/)
  assert.ok(wire && wire.index < start.indexOf('\n  void c.connect()\n'), 'wired before connecting')
})
