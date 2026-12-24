// Remote controller: live events that arrive while a run's history loads are
// kept and put back on top of the replayed log at `done`, once each, for
// Claude and Codex runs; a frame just after `done` that the log already gave
// is dropped. Hand-built fixtures only.
// Run: node --test src/lib/__tests__/controllerHistoryLive.test.mjs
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
const M = await import('../../controller/historyLiveMerge.ts')

const frame = (o) => {
  const payload = parseStreamPayload(o)
  assert.ok(payload, `parsed ${o.kind}`)
  return payload
}
const history = (run_id, events, done = true) =>
  frame({ kind: 'history', run_id, lines: events.map((e) => JSON.stringify(e)), done })
const stream = (run_id, event) => frame({ kind: 'stream', run_id, event })

const init = { type: 'system', subtype: 'init', model: 'claude-x', session_id: 's1' }
const prompt = (text) => ({ type: 'user', message: { role: 'user', content: text } })
const text = (id, t) => ({ type: 'assistant', message: { id, role: 'assistant', content: [{ type: 'text', text: t }] } })
const toolUse = (id, mid = `msg-${id}`) => ({
  type: 'assistant',
  message: { ...(mid ? { id: mid } : {}), role: 'assistant', content: [{ type: 'tool_use', id, name: 'Read', input: { file_path: '/fixture/a.ts' } }] },
})
const toolResult = (id, content) =>
  ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content, is_error: false }] } })
const result = (input) => ({ type: 'result', subtype: 'success', usage: { input_tokens: input, output_tokens: 5 } })
const codexInit = { type: 'system', subtype: 'init', session_id: 'th1', model: 'gpt-fixture' }
// Codex reasoning carries no id.
const thinking = (t) => ({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'thinking', thinking: t }] } })

/** The log's entries, then each live event applied as the live path does. */
function expected(log, ...live) {
  const state = parseStreamLog(log.map((e) => JSON.stringify(e)).join('\n'))
  for (const e of live) applyStreamEvent(state, e)
  return state.entries
}
const entries = (store) => store.state.runs.r1.entries
const tools = (store) => entries(store).filter((e) => e.kind === 'tool')
const kinds = (store, kind) => entries(store).filter((e) => e.kind === kind).length

test('a Claude text that arrives between the batches is shown once, after the log', () => {
  const store = createRunStore()
  const log = [init, prompt('go'), text('m1', 'one'), result(10)]
  store.apply(history('r1', log.slice(0, 3), false))
  store.apply(stream('r1', text('m2', 'two')))
  store.apply(history('r1', log.slice(3)))
  assert.deepEqual(entries(store), expected(log, text('m2', 'two')))
})

test('a live event before the first batch of a reload is kept from the request on', () => {
  const store = createRunStore()
  const first = [init, prompt('go'), text('m1', 'one'), result(10)]
  store.apply(history('r1', first))
  store.beginHistory('r1')
  store.apply(stream('r1', text('m9', 'late')))
  const log = [...first, prompt('again'), text('m3', 'three')]
  store.apply(history('r1', log))
  assert.deepEqual(entries(store), expected(log, text('m9', 'late')))
})

test('a live event the log also holds is shown once, whatever its key order', () => {
  const store = createRunStore()
  const log = [init, prompt('go'), text('m1', 'one'), text('m1', 'two')]
  store.apply(history('r1', log.slice(0, 2), false))
  // The Host re-serializes the live event: another key order than the log line.
  store.apply(stream('r1', { message: { content: [{ text: 'two', type: 'text' }], role: 'assistant', id: 'm1' }, type: 'assistant' }))
  store.apply(history('r1', log.slice(2)))
  assert.deepEqual(entries(store), expected(log))
})

test('a live tool result for a card only in the log lands on that card', () => {
  const store = createRunStore()
  const log = [init, prompt('read it'), toolUse('T1'), text('m2', 'reading')]
  store.apply(history('r1', log.slice(0, 3), false))
  store.apply(stream('r1', toolResult('T1', 'file body')))
  store.apply(history('r1', log.slice(3)))
  assert.deepEqual(entries(store), expected(log, toolResult('T1', 'file body')))
  assert.equal(tools(store).length, 1)
  assert.deepEqual([tools(store)[0].id, tools(store)[0].result.content], ['T1', 'file body'])
  assert.equal(kinds(store, 'user'), 1, 'no orphan entry')
})

test('Codex text, a tool call and its result during the load show once each, in arrival order', () => {
  const store = createRunStore()
  store.apply(frame({ kind: 'run_list', runs: [{ id: 'r1', project_id: 'p1', project_name: 'Fixture', type: 'session', status: 'running', engine: 'codex', created_at: '2026-01-01T00:00:00Z' }] }))
  const log = [codexInit, prompt('go'), text('codex-a', 'first')]
  const live = [text('codex-b', 'second'), toolUse('call_1', null), toolResult('call_1', 'a\nb')]
  store.apply(history('r1', log.slice(0, 2), false))
  for (const e of live) store.apply(stream('r1', e))
  store.apply(history('r1', log.slice(2)))
  assert.deepEqual(entries(store), expected(log, ...live))
  assert.equal(tools(store).length, 1)
})

for (const [engine, id] of [['Claude', 'toolu_1'], ['Codex', 'call_9']]) {
  test(`${engine}: a slimmed log copy and the full live copy of a tool result show once`, () => {
    const full = 'z'.repeat(70_000)
    const slimmed = `${'z'.repeat(65_536)}…[truncated ${70_000 - 65_536} bytes]`
    const store = createRunStore()
    const log = [engine === 'Claude' ? init : codexInit, prompt('go'), toolUse(id, engine === 'Claude' ? `msg-${id}` : null), toolResult(id, slimmed)]
    store.apply(history('r1', log.slice(0, 3), false))
    store.apply(stream('r1', toolResult(id, full)))
    store.apply(history('r1', log.slice(3)))
    assert.deepEqual(entries(store), expected(log))
    assert.equal(tools(store).length, 1)
  })
}

test('a live result the log lacks sets the usage badge', () => {
  const store = createRunStore()
  const log = [init, prompt('go'), text('m1', 'one'), result(10)]
  store.apply(history('r1', log.slice(0, 3), false))
  store.apply(stream('r1', text('m2', 'two')))
  store.apply(stream('r1', result(94)))
  store.apply(history('r1', log.slice(3)))
  assert.equal(store.state.runs.r1.usage.totalTokens, 99)
})

test('with no live frame the entries are the parsed log, as before', () => {
  const store = createRunStore()
  const log = [init, prompt('go'), toolUse('T1'), toolResult('T1', 'body'), text('m1', 'done'), result(10)]
  store.apply(history('r1', log.slice(0, 3), false))
  store.apply(history('r1', log.slice(3)))
  assert.deepEqual(entries(store), parseStreamLog(log.map((e) => JSON.stringify(e)).join('\n')).entries)
})

test('at most the newest 1000 live events are kept for one load, and none after it', () => {
  const store = createRunStore()
  const log = [init, prompt('go')]
  store.beginHistory('r1')
  for (let i = 0; i < 1500; i++) store.apply(stream('r1', text(`m${i}`, `t${i}`)))
  store.apply(history('r1', log))
  const texts = entries(store).filter((e) => e.kind === 'text').map((e) => e.text)
  assert.equal(texts.length, M.HOLD_CAP)
  assert.deepEqual([texts[0], texts.at(-1)], ['t500', 't1499'])
  // Nothing is left over for the next load.
  store.beginHistory('r1')
  store.apply(history('r1', log))
  assert.deepEqual(entries(store), expected(log))
})

test('a live copy of the log\'s last events right after done is shown once', () => {
  const store = createRunStore()
  const log = [init, prompt('go'), text('m1', 'one'), toolUse('T1'), toolResult('T1', 'body'), result(10)]
  store.apply(history('r1', log))
  store.apply(stream('r1', toolResult('T1', 'body')))
  store.apply(stream('r1', result(10)))
  assert.deepEqual(entries(store), expected(log))
  // The next new event is applied.
  store.apply(stream('r1', text('m2', 'next')))
  assert.deepEqual(entries(store), expected(log, text('m2', 'next')))
  // The window has closed: an identical result of a later turn counts again.
  store.apply(stream('r1', result(10)))
  assert.equal(kinds(store, 'result'), 2)
})

test('an id-less last line of the replay, echoed right after done, is shown once', () => {
  const store = createRunStore()
  const log = [codexInit, prompt('go'), text('codex-a1', 'one'), thinking('pondering')]
  store.apply(history('r1', log))
  store.apply(stream('r1', thinking('pondering')))
  assert.deepEqual(entries(store), expected(log))
})

test('the replay\'s last two lines echoed in order right after done are shown once', () => {
  const store = createRunStore()
  const log = [codexInit, prompt('go'), thinking('pondering'), text('codex-a2', 'answer')]
  store.apply(history('r1', log))
  store.apply(stream('r1', thinking('pondering')))
  store.apply(stream('r1', text('codex-a2', 'answer')))
  assert.deepEqual(entries(store), expected(log))
})

for (const [name, lines] of [['an empty', []], ['a stderr-only', ['[stderr] warming up']]]) {
  test(`a reload with ${name} replay keeps the live event that came before its first batch`, () => {
    const store = createRunStore()
    store.apply(history('r1', [codexInit, prompt('go'), text('codex-a1', 'one'), result(10)]))
    store.beginHistory('r1')
    store.apply(stream('r1', text('codex-a9', 'late')))
    store.apply(frame({ kind: 'history', run_id: 'r1', lines, done: true }))
    assert.deepEqual(entries(store).map((e) => e.text), ['late'])
  })
}

test('a new prompt during the load that repeats an older logged prompt is applied', () => {
  const store = createRunStore()
  const log = [codexInit, prompt('yes'), text('codex-a1', 'one'), result(10)]
  store.apply(history('r1', log.slice(0, 2), false))
  store.apply(stream('r1', prompt('yes')))
  store.apply(history('r1', log.slice(2)))
  assert.deepEqual(entries(store), expected(log, prompt('yes')))
})

test('a new Codex reasoning during the load that repeats an older logged one is applied', () => {
  const store = createRunStore()
  const log = [codexInit, prompt('go'), thinking('**Inspecting files**'), text('codex-a1', 'one'), result(10), prompt('again')]
  store.apply(history('r1', log.slice(0, 3), false))
  store.apply(stream('r1', thinking('**Inspecting files**')))
  store.apply(history('r1', log.slice(3)))
  assert.deepEqual(entries(store), expected(log, thinking('**Inspecting files**')))
})

test('an id-less live copy is matched in order in the replay\'s tail, not in the older log', () => {
  const store = createRunStore()
  const log = [codexInit, prompt('go'), thinking('a'), text('codex-a1', 'one'), toolUse('call_1', null), thinking('a')]
  store.apply(history('r1', log.slice(0, 4), false))
  store.apply(stream('r1', toolUse('call_1', null)))
  store.apply(stream('r1', thinking('a')))
  store.apply(history('r1', log.slice(4)))
  assert.deepEqual(entries(store), expected(log))
})

// Lines the Host logs after a result and never streams: its turn marks and the next queued prompt.
const turnEnd = { type: '_puppeteer_turn_end', at: 1 }
const timing = { type: 'turn_timing', engine: 'codex', turn_ms: 1200 }
const hostPrompt = (t) => ({ ...prompt(t), at: 2 })

for (const [name, after] of [['its turn records', [turnEnd, timing]], ['a queued prompt too', [turnEnd, timing, hostPrompt('next')]]]) {
  test(`a Codex result echoed right after done, logged before ${name}, is shown once`, () => {
    const store = createRunStore()
    const log = [codexInit, prompt('go'), text('codex-a1', 'one'), result(10), ...after]
    store.apply(history('r1', log))
    store.apply(stream('r1', result(10)))
    assert.deepEqual(entries(store), expected(log))
  })
}

test('a reload whose replay does not parse keeps the live event even when a line repeats it', () => {
  const store = createRunStore()
  store.apply(history('r1', [codexInit, prompt('go'), text('codex-a1', 'one'), result(10)]))
  store.beginHistory('r1')
  store.apply(stream('r1', text('codex-a9', 'late')))
  store.apply(frame({ kind: 'history', run_id: 'r1', lines: ['[log:warn] notice', JSON.stringify(text('codex-a9', 'late'))], done: true }))
  assert.deepEqual(entries(store).map((e) => e.text), ['late'])
})

test('an identical init without an id right after done is a new event, not an echo', () => {
  const store = createRunStore()
  store.apply(history('r1', [init, text('m1', 'ok'), result(10)]))
  const before = kinds(store, 'system')
  store.apply(stream('r1', init))
  assert.equal(kinds(store, 'system'), before + 1)
})

test('a context_usage record during the load is not kept', () => {
  const holds = M.createLiveHolds()
  holds.open('r1')
  holds.keep('r1', { type: 'context_usage', engine: 'claude', model: 'claude-x', totalTokens: 5, maxTokens: 10 })
  assert.deepEqual(holds.settle('r1', []).fresh, [])
})

test('keys: ids first, then uuid, message id + content, prompt text, fingerprint', () => {
  const k = M.liveEventKey
  assert.deepEqual(k(toolResult('T1', 'x')), { key: 'r\0T1', unique: true })
  assert.deepEqual(k({ ...toolUse('T2'), uuid: 'u1' }), { key: 't\0T2', unique: true })
  assert.deepEqual(k({ ...text('m1', 'hi'), uuid: 'u1' }), { key: 'i\0u1', unique: true })
  assert.equal(k(text('m1', 'hi')).key.startsWith('m\0m1\0'), true)
  assert.notEqual(k(text('m1', 'hi')).key, k(text('m1', 'ho')).key)
  assert.deepEqual(k(prompt('  hello  ')), { key: 'p\0hello', unique: false })
  assert.deepEqual(k(prompt('p'.repeat(2000))).key.length, 2 + 1024)
  assert.equal(k(init).unique, false)
  assert.equal(k(result(1)).unique, false)
  assert.equal(k(thinking('x')).unique, false)
  assert.equal(k(null), null)
  assert.equal(M.lineKey('[stderr] boom'), null)
  assert.equal(M.lineKey(JSON.stringify(result(1))).key, k(result(1)).key)
  // A fingerprint keeps the first 256 units of every string.
  const long = (tail) => ({ type: 'system', subtype: 'status', text: `${'a'.repeat(256)}${tail}` })
  assert.equal(k(long('x')).key, k(long('y')).key)
  assert.notEqual(k({ type: 'system', subtype: 'status', text: 'x' }).key, k({ type: 'system', subtype: 'status', text: 'y' }).key)
})

test('holds: duplicates count, the cap drops the oldest, clear forgets', () => {
  const holds = M.createLiveHolds()
  holds.open('r1')
  holds.keep('r1', result(1))
  holds.keep('r1', result(1))
  assert.equal(holds.settle('r1', [JSON.stringify(result(1))]).fresh.length, 1, 'one log line covers one copy')
  holds.open('r1')
  for (let i = 0; i < M.HOLD_CAP + 5; i++) holds.keep('r1', text(`m${i}`, 'x'))
  const kept = holds.settle('r1', []).fresh
  assert.deepEqual([kept.length, kept[0].message.id], [M.HOLD_CAP, 'm5'])
  assert.deepEqual(holds.settle('r1', []).fresh, [], 'nothing kept after done')
  holds.open('r1')
  holds.keep('r1', text('m1', 'x'))
  holds.clear()
  assert.deepEqual(holds.settle('r1', []).fresh, [])
  // No open load: nothing is kept.
  holds.keep('r2', text('m1', 'x'))
  assert.deepEqual(holds.settle('r2', []).fresh, [])
})

test('every request that replays a log opens the hold before its first batch', () => {
  const conn = readFileSync(new URL('../../controller/connection.ts', import.meta.url), 'utf8')
  const send = conn.slice(conn.indexOf('private sendSealedCommand('))
  const body = send.slice(0, send.indexOf('\n  }\n'))
  assert.match(body, /if \(\(cmd\.action === 'open_run' \|\| cmd\.action === 'request_history'\) && cmd\.run_id\) this\.onHistoryRequest\?\.\(cmd\.run_id\)/)
  const app = readFileSync(new URL('../../controller/App.vue', import.meta.url), 'utf8')
  assert.match(app, /c\.onHistoryRequest = \(runId\) => store\.beginHistory\(runId\)/)
})
