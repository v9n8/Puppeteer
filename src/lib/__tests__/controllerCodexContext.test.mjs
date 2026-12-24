// Remote controller: the Codex context meter folds only run-scoped stream and
// history frames, keeps each run's account, survives history before run_meta and
// a reconnect, and keeps the phone's own policy (no override, warns from 80%).
// Claude runs take the window their engine reports (no override either).
// Run: node --test src/lib/__tests__/controllerCodexContext.test.mjs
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
const C = await import('./codexContextRuntime/claudeEvents.mjs')

const sol = 'gpt-6.2-sol'
const astra = 'gpt-6.2-astra'
const frame = (o) => {
  const payload = parseStreamPayload(o)
  assert.ok(payload, `parsed ${o.kind}`)
  return payload
}
const runRow = (id, engine, status = 'completed') => ({
  id, project_id: 'p1', project_name: 'Fixture', type: 'session', status, engine, created_at: '2026-01-01T00:00:00Z',
})
const meta = (run_id, fields) => frame({ kind: 'run_meta', run_id, ...fields })
const init = (stream, thread = 'th1', model = sol) =>
  ({ type: 'system', subtype: 'init', session_id: thread, contextStreamId: stream, model })
const usage = (seq, data = {}) => ({
  type: 'context_usage', engine: 'codex', accountId: 'a2', threadId: 'th1', model: sol,
  streamId: 's1', seq, turnId: 't1', phase: 'sample', totalTokens: null, maxTokens: null, ...data,
})
const result = (input) => ({ type: 'result', subtype: 'success', model: sol, usage: { input_tokens: input, output_tokens: 0 } })
const options = frame({
  kind: 'engine_model_options', engines: [], codex_models: [{ value: sol, label: 'Sol', context_window: 600_000 }],
  codex_accounts: [{ id: 'a1', label: 'One', is_default: true }, { id: 'a2', label: 'Two', is_default: false }],
  model_sources: [
    { engine: 'codex', account_id: 'a1', models: [{ value: sol, label: 'Sol', context_window: 600_000 }] },
    { engine: 'codex', account_id: 'a2', models: [
      { value: sol, label: 'Sol', context_window: 500_000 }, { value: astra, label: 'Astra', context_window: 272_000 },
    ] },
  ],
})
const history = (run_id, events, done = true) =>
  frame({ kind: 'history', run_id, lines: events.map((e) => JSON.stringify(e)), done })
const stream = (run_id, event) => frame({ kind: 'stream', run_id, event })
const pick = (accountId, model = sol) => ({ engine: 'codex', model, accountId })

function codexStore() {
  const store = createRunStore()
  store.apply(options)
  store.apply(frame({ kind: 'run_list', runs: [runRow('r1', 'codex')] }))
  return store
}

test('live then reopened history give the same reading, and the result total is not a meter', () => {
  const live = codexStore()
  for (const e of [init('s1'), usage(1, { phase: 'scope' }), usage(2, { totalTokens: 112_660, maxTokens: 475_000 }), result(1_281_731)]) {
    live.apply(stream('r1', e))
  }
  const shown = live.codexReadingFor('r1', pick('a2'), 'codex', 'a2')
  assert.deepEqual([shown.tokens, shown.limit, shown.source, shown.percent, shown.rawPercent.toFixed(1)], [112_660, 475_000, 'session', 24, '23.7'])
  assert.equal(live.state.runs.r1.contextTokens, 0)
  assert.equal(live.state.runs.r1.usage.totalTokens, 1_281_731)

  const reopened = codexStore()
  reopened.apply(history('r1', [init('s1'), usage(1, { phase: 'scope' }), usage(2, { totalTokens: 92_238, maxTokens: 475_000 }), result(861_731)]))
  const again = reopened.codexReadingFor('r1', pick('a2'), 'codex', 'a2')
  assert.deepEqual([again.tokens, again.limit, again.percent, again.rawPercent.toFixed(1)], [92_238, 475_000, 19, '19.4'])
  assert.equal(reopened.state.runs.r1.contextTokens, 0)
})

test('a cumulative result alone stays unknown and the run account picks the catalog default', () => {
  const store = codexStore()
  store.apply(meta('r1', { engine: 'codex', model: sol, codex_account_id: 'a2' }))
  store.apply(history('r1', [{ type: 'system', subtype: 'init', session_id: 'th1', model: sol }, result(1_281_731)]))
  const shown = store.codexReadingFor('r1', pick('a2'), 'codex', 'a2')
  assert.deepEqual([shown.tokens, shown.limit, shown.source, shown.percent, shown.level], [null, 500_000, 'catalog', null, null])
  assert.equal(store.state.runs.r1.contextTokens, 0)
  assert.equal(store.codexReadingFor('r1', pick('a2', astra), 'codex', 'a2').limit, 272_000)
  // The active account's row for the same model ID is never borrowed.
  assert.equal(store.codexReadingFor('r1', pick('missing'), 'codex', 'missing').limit, null)
})

test('a fetched Codex run shows the selected model catalog default before it starts', () => {
  const store = createRunStore()
  store.apply(options)
  store.apply(frame({ kind: 'run_list', runs: [runRow('draft', 'codex', 'fetched')] }))
  const shown = store.codexReadingFor('draft', pick('a1'), 'codex', 'a1')
  assert.deepEqual([shown.tokens, shown.limit, shown.source], [null, 600_000, 'catalog'])
  assert.equal(store.codexReadingFor('draft', { engine: 'claude', model: 'claude-x', accountId: null }, 'claude', ''), null)
})

test('history before run_meta: a later account switch drops the old reading', () => {
  const store = codexStore()
  store.apply(history('r1', [init('s1'), usage(1, { totalTokens: 1000, maxTokens: 2000 })]))
  assert.equal(store.codexReadingFor('r1', pick('a2'), 'codex', 'a2').tokens, 1000)
  store.apply(meta('r1', { engine: 'codex', model: sol, codex_account_id: 'a2' }))
  assert.equal(store.codexReadingFor('r1', pick('a2'), 'codex', 'a2').tokens, 1000)
  store.apply(meta('r1', { codex_account_id: 'a1' }))
  const switched = store.codexReadingFor('r1', pick('a1'), 'codex', 'a1')
  assert.deepEqual([switched.tokens, switched.source], [null, 'catalog'])
  // The old account's late record cannot populate the meter again.
  store.apply(stream('r1', usage(2, { totalTokens: 1500 })))
  assert.equal(store.codexReadingFor('r1', pick('a1'), 'codex', 'a1').tokens, null)
})

test('run_meta naming a non-default account before history keeps the replayed reading', () => {
  const store = codexStore()
  store.apply(meta('r1', { engine: 'codex', model: sol, codex_account_id: 'a2' }))
  store.apply(history('r1', [init('s1'), usage(1, { phase: 'scope' }), usage(2, { totalTokens: 1000, maxTokens: 2000 })]))
  assert.deepEqual(Object.values(store.codexReadingFor('r1', pick('a2'), 'codex', 'a2')).slice(0, 3), [1000, 2000, 'session'])
  // The same tail under another run pick is not this run's reading.
  const other = codexStore()
  other.apply(meta('r1', { engine: 'codex', model: sol, codex_account_id: 'a1' }))
  other.apply(history('r1', [init('s1'), usage(1, { phase: 'scope' }), usage(2, { totalTokens: 1000, maxTokens: 2000 })]))
  assert.equal(other.codexReadingFor('r1', pick('a1'), 'codex', 'a1').tokens, null)
})

test('a reconnect replays history without losing newer live evidence', () => {
  const store = codexStore()
  const tail = [init('s1'), usage(1, { phase: 'scope' }), usage(2, { totalTokens: 1000, maxTokens: 4000 })]
  store.apply(history('r1', tail))
  store.apply(stream('r1', usage(3, { totalTokens: 1200 })))
  // Reconnect: the history comes again in two batches, ending before seq 3.
  store.apply(history('r1', tail.slice(0, 2), false))
  store.apply(history('r1', tail.slice(2)))
  const shown = store.codexReadingFor('r1', pick('a2'), 'codex', 'a2')
  assert.deepEqual([shown.tokens, shown.limit], [1200, 4000])
  // A duplicate of the live record does not move anything.
  store.apply(stream('r1', usage(3, { totalTokens: 9999 })))
  assert.equal(store.codexReadingFor('r1', pick('a2'), 'codex', 'a2').tokens, 1200)
  // Console JSON on the output channel is not a measurement.
  store.apply(frame({ kind: 'output', run_id: 'r1', line: JSON.stringify(usage(4, { totalTokens: 7 })), is_stderr: false }))
  assert.equal(store.codexReadingFor('r1', pick('a2'), 'codex', 'a2').tokens, 1200)
})

test('each run keeps its own attribution while another run is in focus', () => {
  const store = codexStore()
  store.apply(frame({ kind: 'run_list', runs: [runRow('r1', 'codex'), runRow('r2', 'codex')] }))
  store.apply(meta('r1', { engine: 'codex', model: sol, codex_account_id: 'a2' }))
  store.apply(meta('r2', { engine: 'codex', model: sol, codex_account_id: 'a1' }))
  store.apply(stream('r1', usage(1, { totalTokens: 3000, maxTokens: 10_000 })))
  store.apply(stream('r2', usage(1, { accountId: 'a2', totalTokens: 4000, maxTokens: 10_000 })))
  assert.equal(store.codexReadingFor('r1', pick('a2'), 'codex', 'a2').tokens, 3000)
  assert.equal(store.codexReadingFor('r2', pick('a1'), 'codex', 'a1').tokens, null)
})

test('the phone keeps its policy: no override and a warning from 80%', () => {
  const store = codexStore()
  for (const [tokens, level, percent] of [[799, 'ok', 80], [800, 'warn', 80], [996, 'warn', 100], [1000, 'over', 100]]) {
    store.apply(stream('r1', usage(tokens, { totalTokens: tokens, maxTokens: 1000 })))
    const shown = store.codexReadingFor('r1', pick('a2'), 'codex', 'a2')
    assert.deepEqual([shown.level, shown.percent, shown.source], [level, percent, 'session'])
  }
})

test('a Claude run keeps the existing meter', () => {
  const store = createRunStore()
  store.apply(frame({ kind: 'run_list', runs: [runRow('c1', 'claude')] }))
  const claudeInit = { type: 'system', subtype: 'init', session_id: 'cs1', model: 'claude-x' }
  const assistant = (input) => ({
    type: 'assistant', message: { id: `m${input}`, role: 'assistant', content: [], usage: { input_tokens: input, output_tokens: 1 } },
  })
  const logged = { type: 'context_usage', engine: 'claude', model: 'claude-x', totalTokens: 5, maxTokens: 10 }
  for (const e of [claudeInit, assistant(1000), logged, assistant(1500), result(9000)]) store.apply(stream('c1', e))
  const claude = createRunStore()
  for (const e of [claudeInit, assistant(1000), assistant(1500), result(9000)]) claude.apply(stream('c1', e))
  assert.equal(store.codexReadingFor('c1', null, 'claude', ''), null)
  assert.equal(store.state.runs.c1.contextTokens, claude.state.runs.c1.contextTokens)
  assert.ok(store.state.runs.c1.contextTokens > 0)
  store.apply(stream('c1', { type: 'system', subtype: 'compact_boundary' }))
  assert.equal(store.state.runs.c1.contextTokens, 0)
})

function claudeStore(runId = 'c1') {
  const store = createRunStore()
  store.apply(frame({ kind: 'run_list', runs: [runRow(runId, 'claude', 'running')] }))
  store.apply(meta(runId, { engine: 'claude', model: 'opus', permission_mode: '' }))
  return store
}
const claudeShown = (store, runId = 'c1') => {
  const run = store.state.runs[runId]
  const { limit, source } = store.claudeLimitFor(runId, run.model)
  return { tokens: run.contextTokens, limit, source }
}

test('a Claude run takes the reported window live and from history', () => {
  const store = claudeStore()
  const turn = C.measuredTurn('sess-1', C.C2, C.live)
  for (const e of turn.slice(0, 3)) store.apply(stream('c1', e))
  assert.deepEqual(claudeShown(store), { tokens: C.C2.tokens, limit: 400_000, source: 'estimate' })
  store.apply(stream('c1', turn[3]))
  assert.deepEqual(claudeShown(store), { tokens: C.C2.tokens, limit: 400_000, source: 'session' })
  assert.equal(store.codexReadingFor('c1', null, 'claude', ''), null)
  // The finished run's log, reopened: the full record line replays to the same window.
  const reopened = claudeStore('c2')
  reopened.apply(history('c2', C.measuredTurn('sess-2', C.C2)))
  assert.deepEqual(claudeShown(reopened, 'c2'), { tokens: C.C2.tokens, limit: 400_000, source: 'session' })
  // A model change live drops it until the new model reports.
  store.apply(stream('c1', C.init('sess-1', C.SONNET)))
  assert.deepEqual([claudeShown(store).limit, claudeShown(store).source], [200_000, 'estimate'])
  store.apply(stream('c1', C.live(C.C2)))
  assert.equal(claudeShown(store).source, 'estimate', 'a late record for the old model')
  store.apply(stream('c1', C.live(C.C4)))
  assert.deepEqual([claudeShown(store).limit, claudeShown(store).source], [200_000, 'session'])
})

test('the phone ignores the override for Claude', () => {
  const store = claudeStore()
  for (const e of C.measuredTurn('sess-1', C.C2, C.live)) store.apply(stream('c1', e))
  // The store has no override input: the reported window always applies on the phone.
  assert.equal(store.claudeLimitFor.length, 2)
  assert.deepEqual(claudeShown(store), { tokens: C.C2.tokens, limit: 400_000, source: 'session' })
  assert.equal(store.claudeLimitFor('missing', C.OPUS), null)
})

test('Claude compact resets occupancy and keeps the limit', () => {
  const store = claudeStore()
  for (const e of C.measuredTurn('sess-1', C.C2, C.live)) store.apply(stream('c1', e))
  store.apply(stream('c1', C.compact(C.POST_COMPACT)))
  assert.deepEqual(claudeShown(store), { tokens: 0, limit: 400_000, source: 'session' })
  store.apply(stream('c1', C.usage('m-next', 30_000)))
  assert.deepEqual(claudeShown(store), { tokens: 30_000, limit: 400_000, source: 'session' })
})

test('reopening a Claude run takes the window from the log, not the one kept from before', () => {
  const store = claudeStore()
  // Opened on Opus with C2, then closed: no live events reach the phone meanwhile.
  store.apply(history('c1', C.measuredTurn('sess-1', C.C2)))
  assert.deepEqual(claudeShown(store), { tokens: C.C2.tokens, limit: 400_000, source: 'session' })
  // Reopened after the run moved to Sonnet and reported its own window.
  const moved = [...C.measuredTurn('sess-1', C.C2), C.init('sess-1', C.SONNET), C.usage('m-s', C.C4.tokens, C.SONNET), C.result(), C.record(C.C4)]
  store.apply(history('c1', moved))
  assert.deepEqual(claudeShown(store), { tokens: C.C4.tokens, limit: 200_000, source: 'session' })
  // Same model, another window in the log (1M): the log wins too.
  store.apply(history('c1', [...C.measuredTurn('sess-1', C.C2), C.init('sess-1'), C.record(C.C3)]))
  assert.deepEqual(claudeShown(store), { tokens: C.C2.tokens, limit: 1_000_000, source: 'session' })
})

test('a late record folded while history loads does not beat the log model', () => {
  const store = claudeStore()
  store.apply(history('c1', C.measuredTurn('sess-1', C.C2)))
  // Reopen: the first batch arrives, then a late Opus record, then the rest ending on Sonnet.
  const log = [...C.measuredTurn('sess-1', C.C2), C.init('sess-1', C.SONNET), C.usage('m-s', C.C4.tokens, C.SONNET)]
  store.apply(history('c1', log.slice(0, 2), false))
  store.apply(stream('c1', C.live(C.C2)))
  store.apply(history('c1', log.slice(2)))
  assert.deepEqual(claudeShown(store), { tokens: C.C4.tokens, limit: 200_000, source: 'estimate' })
})

test('a Claude run reads the record measured after /compact, from history and live', () => {
  const compacted = [...C.measuredTurn('sess-1', C.C2), C.compact(C.POST_COMPACT), C.compactResult()]
  const measured = C.record(C.C2, { totalTokens: C.MEASURED })
  // Reopened: the log line carries totalTokens.
  const store = claudeStore()
  store.apply(history('c1', [...compacted, measured]))
  assert.deepEqual(claudeShown(store), { tokens: C.MEASURED, limit: 400_000, source: 'session' })
  store.apply(stream('c1', C.usage('m-next', 30_000)))
  assert.deepEqual(claudeShown(store), { tokens: 30_000, limit: 400_000, source: 'session' })
  // Live: the streamed record ends the reset at once; one without a usable total does not.
  const phone = claudeStore()
  for (const e of [...C.measuredTurn('sess-1', C.C2, C.live), C.compact(C.POST_COMPACT), C.compactResult(), C.live(C.C2, { totalTokens: null })]) {
    phone.apply(stream('c1', e))
  }
  assert.deepEqual(claudeShown(phone), { tokens: 0, limit: 400_000, source: 'session' })
  phone.apply(stream('c1', C.live(C.C2, { totalTokens: C.MEASURED })))
  assert.deepEqual(claudeShown(phone), { tokens: C.MEASURED, limit: 400_000, source: 'session' })
  phone.apply(stream('c1', C.usage('m-next', 30_000)))
  assert.equal(claudeShown(phone).tokens, 30_000)
  // A record before the compacting turn's result may be a late one from before it.
  const early = claudeStore()
  for (const e of [...C.measuredTurn('sess-1', C.C2, C.live), C.compact(C.POST_COMPACT), measured]) early.apply(stream('c1', e))
  assert.equal(claudeShown(early).tokens, 0)
})

test('a reopened Claude tail without an init is scoped by its newest reply', () => {
  const store = claudeStore()
  store.apply(history('c1', [C.record(C.C2), C.usage('m-s', C.C4.tokens, C.SONNET), C.result()]))
  assert.equal(store.state.runs.c1.model, null)
  assert.deepEqual(claudeShown(store), { tokens: C.C4.tokens, limit: 200_000, source: 'estimate' })
})

test('the measured reading after /compact ends at another model\'s init and the reset returns', () => {
  const store = claudeStore()
  for (const e of [...C.measuredTurn('sess-1', C.C2, C.live), C.compact(C.POST_COMPACT), C.compactResult(), C.live(C.C2, { totalTokens: C.MEASURED })]) {
    store.apply(stream('c1', e))
  }
  assert.equal(claudeShown(store).tokens, C.MEASURED)
  store.apply(stream('c1', C.init('sess-1', C.SONNET)))
  assert.deepEqual(claudeShown(store), { tokens: 0, limit: 200_000, source: 'estimate' })
  store.apply(stream('c1', C.usage('m-s', 30_000, C.SONNET)))
  assert.equal(claudeShown(store).tokens, 30_000)
})

test('a live init for another model while history loads drops the log\'s measurement after /compact', () => {
  const log = [...C.measuredTurn('sess-1', C.C2), C.compact(C.POST_COMPACT), C.compactResult(), C.record(C.C2, { totalTokens: C.MEASURED })]
  const store = claudeStore()
  store.apply(history('c1', log.slice(0, 2), false))
  store.apply(stream('c1', C.init('sess-1', C.SONNET)))
  store.apply(history('c1', log.slice(2)))
  assert.equal(claudeShown(store).tokens, C.POST_COMPACT)
  // Without the switch the log's measurement shows.
  const same = claudeStore()
  same.apply(history('c1', log))
  assert.equal(claudeShown(same).tokens, C.MEASURED)
})

test('a tail that starts at /compact keeps its measurement until a live init for another model resets it', () => {
  const store = claudeStore()
  store.apply(history('c1', [C.compact(C.POST_COMPACT), C.compactResult(), C.record(C.C4, { totalTokens: C.MEASURED })]))
  assert.equal(claudeShown(store).tokens, C.MEASURED)
  store.apply(stream('c1', C.init('sess-1', C.OPUS)))
  assert.deepEqual(claudeShown(store), { tokens: 0, limit: 400_000, source: 'estimate' })
})

test('a reconnect tail without an init keeps the model the phone knew for the window', () => {
  const store = claudeStore()
  store.apply(history('c1', [C.init('sess-1', C.OPUS), C.usage('m-o', 30_000, C.OPUS), C.result()]))
  store.apply(stream('c1', C.init('sess-1', C.OPUS)))
  // The reconnect tail starts after the Opus init; its record names Sonnet. It comes in two batches.
  store.apply(history('c1', [C.compact(C.POST_COMPACT)], false))
  store.apply(history('c1', [C.compactResult(), C.record(C.C4, { totalTokens: C.MEASURED })]))
  assert.equal(store.state.runs.c1.model, C.OPUS)
  assert.deepEqual(claudeShown(store), { tokens: C.POST_COMPACT, limit: 400_000, source: 'estimate' })
  // A live init for the same model keeps the log's figure: the Sonnet measurement was never shown.
  store.apply(stream('c1', C.init('sess-1', C.OPUS)))
  assert.deepEqual(claudeShown(store), { tokens: C.POST_COMPACT, limit: 400_000, source: 'estimate' })
  store.apply(stream('c1', C.usage('m-o2', 31_000, C.OPUS)))
  assert.equal(claudeShown(store).tokens, 31_000)
})

test('a reconnect tail\'s newest reply names the model over the one the phone knew', () => {
  const store = claudeStore()
  store.apply(history('c1', [C.init('sess-1', C.OPUS), C.usage('m-o', 30_000, C.OPUS), C.result()]))
  store.apply(stream('c1', C.init('sess-1', C.OPUS)))
  // The run moved to Sonnet while the phone was away; the tail starts after that init.
  const tail = [C.usage('m-s', 40_000, C.SONNET), C.result(), C.compact(C.POST_COMPACT), C.compactResult(), C.record(C.C4, { totalTokens: C.MEASURED })]
  store.apply(history('c1', tail))
  assert.equal(store.state.runs.c1.model, null)
  assert.deepEqual(claudeShown(store), { tokens: C.MEASURED, limit: 200_000, source: 'session' })
})

test('a newer live reply moves the window off a reconnect tail\'s reply model', () => {
  const store = claudeStore()
  store.apply(history('c1', [C.init('sess-1', C.OPUS), C.usage('m-o', 30_000, C.OPUS), C.result()]))
  store.apply(stream('c1', C.init('sess-1', C.OPUS)))
  store.apply(history('c1', [C.usage('m-s', 40_000, C.SONNET), C.result(), C.record(C.C4)]))
  assert.deepEqual(claudeShown(store), { tokens: 40_000, limit: 200_000, source: 'session' })
  // An Opus reply without an init: Sonnet's window is not shown as measured for it; the estimate is Opus's.
  store.apply(stream('c1', C.usage('m-o2', 50_000, C.OPUS)))
  assert.deepEqual(claudeShown(store), { tokens: 50_000, limit: 400_000, source: 'estimate' })
})

test('a second reconnect does not keep the first tail\'s reply model over a newer live reply', () => {
  const store = claudeStore()
  store.apply(history('c1', [C.init('sess-1', C.OPUS), C.usage('m-o', 30_000, C.OPUS), C.result()]))
  store.apply(stream('c1', C.init('sess-1', C.OPUS)))
  store.apply(history('c1', [C.usage('m-s', 40_000, C.SONNET), C.result(), C.record(C.C4)]))
  // The second tail holds neither an init nor a reply.
  store.apply(history('c1', [C.record(C.C4)]))
  assert.equal(store.state.runs.c1.model, null)
  store.apply(stream('c1', C.usage('m-o2', 50_000, C.OPUS)))
  assert.deepEqual(claudeShown(store), { tokens: 50_000, limit: 400_000, source: 'estimate' })
})

test('a live init while the reconnect tail loads names the model over the tail\'s own', () => {
  const store = claudeStore()
  store.apply(history('c1', [C.init('sess-1', C.OPUS), C.usage('m-o', 30_000, C.OPUS), C.result()]))
  // Over the tail's reply.
  store.apply(history('c1', [C.usage('m-s', 40_000, C.SONNET)], false))
  store.apply(stream('c1', C.init('sess-1', C.OPUS)))
  store.apply(history('c1', [C.result()]))
  assert.equal(store.state.runs.c1.model, C.OPUS)
  // Over the tail's init.
  store.apply(history('c1', [C.init('sess-1', C.OPUS), C.usage('m-o', 30_000, C.OPUS)], false))
  store.apply(stream('c1', C.init('sess-1', C.SONNET)))
  store.apply(history('c1', [C.result()]))
  assert.equal(store.state.runs.c1.model, C.SONNET)
})

test('a reconnect tail after a switch from Codex keeps no Codex model for the Claude window', () => {
  const store = createRunStore()
  store.apply(frame({ kind: 'run_list', runs: [runRow('c1', 'codex', 'running')] }))
  // A Codex model whose name estimate (272k) differs from Claude's.
  const codex = 'gpt-5.5-codex'
  store.apply(meta('c1', { engine: 'codex', model: codex, permission_mode: '' }))
  store.apply(history('c1', [init('s1', 'th1', codex), result(5)]))
  store.apply(stream('c1', init('s1', 'th1', codex)))
  store.apply(frame({ kind: 'run_list', runs: [runRow('c1', 'claude', 'running')] }))
  store.apply(meta('c1', { engine: 'claude', model: 'opus', permission_mode: '' }))
  store.apply(history('c1', [C.compact(C.POST_COMPACT), C.compactResult()]))
  assert.equal(store.state.runs.c1.model, null)
  assert.deepEqual(claudeShown(store), { tokens: C.POST_COMPACT, limit: 200_000, source: 'estimate' })
})
