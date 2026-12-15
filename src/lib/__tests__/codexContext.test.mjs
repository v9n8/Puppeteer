import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

register('data:text/javascript,' + encodeURIComponent(`
  export async function resolve(spec, ctx, next) {
    if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
    return next(spec, ctx)
  }
`))
const {
  foldCodexContext, createCodexContext, mergeCodexHistory, reconcileCodexContext, resolveCodexReading,
  reloadCodexHistory, runContextSelection,
} = await import('../codexContext.ts')
const { parseStreamLogWindow } = await import('../streamEvents.ts')

const model = 'gpt-6.2-sol'
const init = (stream = 's1', thread = 'th1', id = model) =>
  ({ type: 'system', subtype: 'init', session_id: thread, contextStreamId: stream, model: id })
const event = (seq, data = {}) => ({
  type: 'context_usage', engine: 'codex', accountId: 'a1', threadId: 'th1', model,
  streamId: 's1', seq, turnId: 't1', phase: 'sample', totalTokens: null, maxTokens: null, ...data,
})
const scope = (seq, data) => event(seq, { phase: 'scope', ...data })
const compact = (seq, data) => ({
  type: 'system', subtype: 'compact_boundary', contextStreamId: 's1', seq, threadId: 'th1',
  turnId: 't1', compact_metadata: { post_tokens: 1 }, ...data,
})
const fold = (...events) => events.reduce(foldCodexContext, createCodexContext())
const reading = (state, opts = {}) => resolveCodexReading(state, opts)
const result = (input, id = model) => ({
  type: 'result', model: id, usage: { input_tokens: input, output_tokens: 0 },
})

test('replays request occupancy independently of result accounting', () => {
  for (const [tokens, usage, raw, percent] of [[112660, 1281731, '23.7', 24], [92238, 861731, '19.4', 19]]) {
    const parsed = parseStreamLogWindow(
      [init(), scope(1), event(2, { totalTokens: tokens, maxTokens: 475000 }), result(usage)].map(JSON.stringify),
    )
    const shown = reading(parsed.codexContext)
    assert.equal(shown.tokens, tokens)
    assert.equal(shown.limit, 475000)
    assert.equal(shown.rawPercent.toFixed(1), raw)
    assert.equal(shown.percent, percent)
    assert.equal(parsed.contextTokens, 0)
    assert.equal(parsed.entries.at(-1).total_tokens, usage)
  }
})

test('ignores invalid fields, conflicting identities, old turns and duplicate seq', () => {
  const first = fold(init(), scope(1), event(2, { totalTokens: 100, maxTokens: 1000 }),
    scope(3, { turnId: 'a' }))
  for (const conflicting of [
    { turnId: 't1' }, { streamId: 'other' }, { accountId: 'b' }, { accountId: null },
    { threadId: 'foreign' }, { model: 'other' }, { seq: 3 }, { phase: 'bad' },
  ]) {
    assert.equal(foldCodexContext(first, event(4, { turnId: 'a', maxTokens: 700, ...conflicting })), first)
  }
  const next = foldCodexContext(first, event(4, { turnId: 'a', totalTokens: 100.5, maxTokens: 1200 }))
  assert.deepEqual([next.tokens, next.limit], [100, 1200])
  assert.equal(foldCodexContext(next, event(5, { turnId: 'a', totalTokens: 200 })).limit, 1200)
})

test('clears on actual model switches and ignores a repeated picker baseline', () => {
  const chosen = { engine: 'codex', accountId: 'a1', model }
  let s = reconcileCodexContext(createCodexContext(), chosen)
  const fallback = { model: 'gpt-6.2-astra', turnId: 'retry' }
  for (const e of [init(), scope(1), event(2, { totalTokens: 120, maxTokens: 900 }), scope(3, fallback)]) {
    s = foldCodexContext(s, e)
  }
  assert.deepEqual([s.model, s.tokens, s.limit], [fallback.model, null, null])
  s = foldCodexContext(s, event(4, { ...fallback, totalTokens: 220, maxTokens: 800 }))
  assert.equal(reconcileCodexContext(s, chosen), s)
  assert.equal(reconcileCodexContext(s, { ...chosen, model: 'new' }).tokens, null)
  assert.equal(foldCodexContext(s, scope(5, { turnId: 'restore' })).limit, null)
  assert.equal(reconcileCodexContext(s, { ...chosen, accountId: 'a2' }).tokens, null)
  assert.equal(reconcileCodexContext(s, { ...chosen, engine: 'claude' }).limit, null)
})

test('same tuple survives resume and retired producers cannot reactivate', () => {
  const old = fold(init(), scope(1), event(2, { totalTokens: 120, maxTokens: 1000 }))
  const resumed = foldCodexContext(old, init('s2'))
  assert.deepEqual([resumed.tokens, resumed.limit], [120, 1000])
  for (const late of [init(), scope(10), event(11, { maxTokens: 2000 })]) {
    assert.equal(foldCodexContext(resumed, late), resumed)
  }
  assert.equal(foldCodexContext(resumed, init('s3', 'th2')).tokens, null)
})

test('compaction marks only the compatible count stale until a valid count follows', () => {
  const s = fold(init(), scope(1), event(2, { totalTokens: 112660, maxTokens: 475000 }))
  assert.equal(foldCodexContext(s, compact(3, { turnId: 'old' })), s)
  const stale = [compact(3), event(4, { totalTokens: 0, maxTokens: 475001 })].reduce(foldCodexContext, s)
  assert.deepEqual([stale.tokens, stale.limit, reading(stale).stale], [112660, 475001, true])
  assert.equal(reading(foldCodexContext(stale, event(5, { totalTokens: 25701 }))).stale, false)
  assert.equal(reading(fold(compact(3))).stale, false)
})

test('fork invalidates the copied prefix including the model and order cursor', () => {
  const marker = { type: '_puppeteer_fork' }
  const parent = fold(init(), scope(1), event(2, { totalTokens: 500, maxTokens: 1000 }), marker)
  assert.deepEqual([parent.tokens, parent.limit, parent.model], [null, null, null])
  assert.equal(foldCodexContext(parent, event(3, { totalTokens: 550 })).tokens, null)
  assert.equal(foldCodexContext(parent, init('child', 'th2')).tokens, null)
})

test('legacy measurements require an enclosing init and do not transfer after a result model change', () => {
  const old = { type: 'context_usage', engine: 'codex', model, totalTokens: 150, maxTokens: 2000 }
  const start = { type: 'system', subtype: 'init', model, session_id: 'th1' }
  assert.equal(fold(old).tokens, null)
  assert.equal(fold(start, { ...old, threadId: 'th1' }).tokens, null)
  assert.equal(fold(start, old, { ...old, totalTokens: 125 }, result(5000)).tokens, 125)
  assert.equal(fold(start, old, result(5000, 'other')).limit, null)
  assert.equal(reading(fold(result(1000))).tokens, null)
})

test('a self-contained tail and newer live records merge without reviving a retired value', () => {
  const history = fold(event(2, { totalTokens: 150, maxTokens: 2000 }))
  const live = fold(event(3, { totalTokens: 160 }))
  assert.deepEqual([mergeCodexHistory(history, live).tokens, mergeCodexHistory(history, live).limit], [160, 2000])
  const boundary = fold(compact(3))
  const stale = mergeCodexHistory(history, boundary)
  assert.deepEqual([stale.tokens, reading(stale).stale], [150, true])
  const nextModel = fold(init(), scope(4, { model: 'other', turnId: 'new' }))
  assert.equal(mergeCodexHistory(history, nextModel).limit, null)
})

test('a reloaded history page keeps live state and a pending scope, else takes the page', () => {
  const page = fold(event(2, { totalTokens: 150, maxTokens: 2000 }))
  const live = fold(event(3, { totalTokens: 160 }))
  assert.equal(reloadCodexHistory(page, createCodexContext(), live).tokens, 160)
  const pending = reconcileCodexContext(page, { accountChoice: 'a2', accountId: 'a2' })
  assert.equal(reloadCodexHistory(page, pending).awaitingScope, true)
  assert.equal(reloadCodexHistory(page, live), page)
  assert.deepEqual(runContextSelection({ engine: 'codex', codex_account_id: '' }), { engine: 'codex', accountId: undefined })
  assert.deepEqual(runContextSelection(undefined), { engine: undefined, accountId: undefined })
})

test('resolves override, session, catalog and unknown while formatting the raw threshold', () => {
  const s = fold(event(1, { totalTokens: 996, maxTokens: 1000 }))
  assert.deepEqual(reading(s, { override: '2000', catalog: 3000 }), {
    tokens: 996, limit: 2000, stale: false, source: 'override', rawPercent: 49.8, percent: 50, level: 'ok',
  })
  for (const override of [null, '', ' ', '-1', '0', '1.5', 'Infinity', '9007199254740992']) {
    assert.equal(reading(s, { override, catalog: 3000 }).source, 'session')
  }
  assert.equal(reading(s).percent, 100)
  assert.equal(reading(s).level, 'warn')
  for (const [tokens, level] of [[799, 'ok'], [800, 'warn'], [1000, 'over'], [1300, 'over']]) {
    assert.equal(reading(fold(event(1, { totalTokens: tokens, maxTokens: 1000 }))).level, level)
  }
  assert.equal(reading(s, { warnPercent: 99.8 }).level, 'ok')
  assert.equal(reading(fold(), { catalog: 3000 }).source, 'catalog')
  assert.deepEqual(reading(fold(event(1, { totalTokens: 400, maxTokens: 0 }))), {
    tokens: 400, limit: null, stale: false, source: 'unknown', rawPercent: null, percent: null, level: null,
  })
})

test('a Codex log with only cumulative usage stays unknown while a catalog limit still shows', () => {
  const lines = [
    { type: 'system', subtype: 'init', session_id: 'th1', model },
    { type: 'assistant', message: { id: 'm1', role: 'assistant', content: [], usage: { input_tokens: 900, output_tokens: 10 } } },
    result(1281731),
  ].map(JSON.stringify)
  const parsed = parseStreamLogWindow(lines, { contextSelection: { engine: 'codex', accountId: 'a1' } })
  assert.equal(parsed.contextTokens, 0)
  assert.equal(parsed.cacheTtlMs, null)
  assert.deepEqual(reading(parsed.codexContext, { catalog: 500000 }), {
    tokens: null, limit: 500000, stale: false, source: 'catalog', rawPercent: null, percent: null, level: null,
  })
})

test('a legacy compact keeps the earlier count stale through a zero-only record', () => {
  const start = { type: 'system', subtype: 'init', model, session_id: 'th1' }
  const old = (totalTokens, maxTokens = 2000) => ({ type: 'context_usage', engine: 'codex', model, totalTokens, maxTokens })
  const boundary = { type: 'system', subtype: 'compact_boundary', compact_metadata: { post_tokens: 1 } }
  const lines = [start, old(150), boundary, old(0, 0)].map(JSON.stringify)
  const stale = parseStreamLogWindow(lines, { contextSelection: { engine: 'codex' } }).codexContext
  assert.deepEqual([reading(stale).tokens, reading(stale).limit, reading(stale).stale], [150, 2000, true])
  const fresh = foldCodexContext(stale, old(40, null))
  assert.deepEqual([reading(fresh).tokens, reading(fresh).stale], [40, false])
})

test('a Claude log keeps the existing meter beside Claude context records', () => {
  const assistant = (input) => ({
    type: 'assistant', message: { id: `m${input}`, role: 'assistant', content: [], usage: { input_tokens: input, output_tokens: 1 } },
  })
  const claude = [{ type: 'system', subtype: 'init', session_id: 'c1', model: 'claude-x' }, assistant(1000), assistant(1500)]
  const logged = { type: 'context_usage', engine: 'claude', model: 'claude-x', totalTokens: 5, maxTokens: 10 }
  const boundary = { type: 'system', subtype: 'compact_boundary', compact_metadata: { post_tokens: 700 } }
  const base = parseStreamLogWindow([...claude, boundary].map(JSON.stringify))
  for (const contextSelection of [undefined, { engine: 'claude' }]) {
    const parsed = parseStreamLogWindow([...claude, logged, boundary].map(JSON.stringify), { contextSelection })
    assert.deepEqual([parsed.contextTokens, parsed.contextStale, parsed.cacheTtlMs], [base.contextTokens, base.contextStale, base.cacheTtlMs])
    assert.equal(parsed.contextTokens, 700)
    assert.equal(parsed.codexContext.engine, null)
  }
})

test('late metadata before any measurement does not hold back the next record', () => {
  let s = reconcileCodexContext(createCodexContext(), { engine: 'codex', accountChoice: 'a2' })
  s = reconcileCodexContext(s, { accountChoice: 'a1', accountId: 'a1', model })
  assert.equal(s.awaitingScope, false)
  s = foldCodexContext(s, event(1, { accountId: 'a1', totalTokens: 300, maxTokens: 1000 }))
  assert.deepEqual([s.tokens, s.limit], [300, 1000])
  // Once measured, a new pick still drops the reading and waits for its scope.
  const picked = reconcileCodexContext(s, { accountChoice: 'a2', accountId: 'a2' })
  assert.deepEqual([picked.tokens, picked.limit, picked.awaitingScope], [null, null, true])
  assert.equal(foldCodexContext(picked, event(2, { accountId: 'a2', totalTokens: 10 })), picked)
})
