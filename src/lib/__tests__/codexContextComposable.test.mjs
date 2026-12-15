// The desktop Codex context meter composable (useCodexContext): catalog default
// for the run's own account before a start, override and warning settings, a
// deliberate pick on a reopened run, and Claude's engine-reported window. Runs the
// real composable over Vue refs; the stores are plain fixtures.
// Run: node --test src/lib/__tests__/codexContextComposable.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

const src = new URL('../../', import.meta.url).href
register('data:text/javascript,' + encodeURIComponent(`
  export async function resolve(spec, ctx, next) {
    if (spec.startsWith('@/')) spec = ${JSON.stringify(src)} + spec.slice(2)
    if ((spec.startsWith('.') || spec.startsWith('file:')) && !/\\.([cm]?[jt]s|json)$/.test(spec)) {
      return next(spec + '.ts', ctx)
    }
    return next(spec, ctx)
  }
`))
const { computed, reactive, ref, shallowRef } = await import('vue')
const { useCodexContext } = await import('../../components/sessions/useCodexContext.ts')
const { createCodexContext, foldCodexContext } = await import('../codexContext.ts')
const { parseStreamLogWindow } = await import('../streamEvents.ts')
const C = await import('./codexContextRuntime/claudeEvents.mjs')

const sol = 'gpt-6.2-sol'
const astra = 'gpt-6.2-astra'
const scanned = (key, models) => ({
  account_key: key, account_label: key, source: 'codex debug models', lifetime: 'fixture', refreshed_at: 't', models,
})
const catalogState = () => ({
  byAccount: {
    codex: {
      a1: scanned('a1', [{ value: sol, label: 'Sol', context_window: 600_000 }]),
      a2: scanned('a2', [{ value: sol, label: 'Sol', context_window: 500_000 }, { value: astra, label: 'Astra', context_window: 272_000 }]),
    },
    claude: {},
  },
  activeKey: { codex: 'a1', claude: 'default' },
  validation: {},
})
const usage = (seq, data = {}) => ({
  type: 'context_usage', engine: 'codex', accountId: 'a2', threadId: 'th1', model: sol,
  streamId: 's1', seq, turnId: 't1', phase: 'sample', totalTokens: null, maxTokens: null, ...data,
})

function fixture({ run = {}, pick = {}, settings = {}, live } = {}) {
  const calls = []
  const runRow = ref({ id: 'r1', engine: 'codex', status: 'completed', session_id: 'th1', model: sol, codex_account_id: null, ...run })
  const selection = ref({ runId: 'r1', projectId: 'p1', engine: 'codex', accountId: 'a2', model: sol, locked: true, ready: true, ...pick })
  const session = shallowRef(live)
  const core = {
    currentRun: computed(() => runRow.value),
    currentRunId: ref('r1'),
    session: computed(() => session.value),
    selection: computed(() => selection.value),
    modelOverride: computed(() => selection.value?.model ?? ''),
    accountDefaults: computed(() => ({ claude: null, codex: 'a1' })),
    appSettings: reactive({ settings: { ...settings } }),
    // The meter only reads the loaded catalog; any other use is counted.
    modelCatalog: new Proxy({ state: catalogState() }, {
      get(target, key) {
        if (key !== 'state') calls.push(String(key))
        return target[key]
      },
    }),
    codexHistory: { state: shallowRef(createCodexContext()) },
  }
  const log = {
    historyContextTokens: ref(0), historyContextStale: ref(false), historyModel: ref(null), historyCacheTtlMs: ref(null),
    viewingLogRunId: ref(null),
  }
  return { meter: useCodexContext(core, log), core, log, runRow, selection, session, calls }
}

function openHistory(f, events) {
  f.log.viewingLogRunId.value = 'r1'
  f.core.codexHistory.state.value = parseStreamLogWindow(events.map((e) => JSON.stringify(e)), {
    contextSelection: { engine: 'codex', accountId: f.runRow.value.codex_account_id || undefined },
  }).codexContext
}

test('a fetched Codex run shows the catalog default of its applicable account before it starts', () => {
  const f = fixture({ run: { status: 'fetched', session_id: null }, pick: { locked: false } })
  assert.deepEqual(
    [f.meter.codexReading.value.tokens, f.meter.codexReading.value.limit, f.meter.codexReading.value.source],
    [null, 500_000, 'catalog'],
  )
  f.selection.value = { ...f.selection.value, model: astra }
  assert.equal(f.meter.codexReading.value.limit, 272_000)
  f.selection.value = { ...f.selection.value, accountId: 'missing' }
  assert.equal(f.meter.codexReading.value.limit, null)
  assert.equal(f.meter.contextTokens.value, 0)
  assert.deepEqual(f.calls, [])
})

test('override and warning settings apply at once and clearing restores the automatic source', () => {
  const f = fixture()
  openHistory(f, [usage(1, { totalTokens: 300_000, maxTokens: 475_000 })])
  const shown = () => f.meter.codexReading.value
  assert.deepEqual([shown().limit, shown().source, shown().level], [475_000, 'session', 'ok'])
  f.core.appSettings.settings.context_limit_override = '350000'
  assert.deepEqual([shown().limit, shown().source, shown().level, shown().percent], [350_000, 'override', 'warn', 86])
  f.core.appSettings.settings.context_warn_percent = '90'
  assert.equal(shown().level, 'ok')
  for (const invalid of ['', '0', '-5', '1.5', 'abc']) {
    f.core.appSettings.settings.context_limit_override = invalid
    assert.equal(shown().source, 'session')
  }
  f.core.appSettings.settings.context_warn_percent = '50'
  assert.equal(shown().level, 'warn')
  assert.deepEqual(f.calls, [])
})

test('a deliberate pick on a reopened run drops the shown reading at once', () => {
  const f = fixture()
  openHistory(f, [usage(1, { totalTokens: 1000, maxTokens: 4000 })])
  assert.deepEqual([f.meter.codexReading.value.tokens, f.meter.codexReading.value.limit], [1000, 4000])
  f.selection.value = { ...f.selection.value, model: astra }
  assert.deepEqual(
    [f.meter.codexReading.value.tokens, f.meter.codexReading.value.limit, f.meter.codexReading.value.source],
    [null, 272_000, 'catalog'],
  )
})

test('newer live evidence wins over a reopened tail of the same run', () => {
  let live = createCodexContext()
  for (const e of [usage(1, { totalTokens: 1000, maxTokens: 4000 }), usage(2, { totalTokens: 1500 })]) live = foldCodexContext(live, e)
  const f = fixture({ live: reactive({ codexContext: live, contextTokens: 0, contextStale: false, model: sol }) })
  openHistory(f, [usage(1, { totalTokens: 1000, maxTokens: 4000 })])
  assert.deepEqual([f.meter.codexReading.value.tokens, f.meter.codexReading.value.limit], [1500, 4000])
})

test('a Claude run keeps the existing meter and has no Codex reading', () => {
  const live = reactive({ codexContext: createCodexContext(), contextTokens: 1200, contextStale: true, model: 'claude-x', cacheTtlMs: 300_000 })
  const f = fixture({ run: { engine: 'claude', model: 'claude-x' }, pick: { engine: 'claude', model: 'claude-x', accountId: null }, live })
  assert.equal(f.meter.codexReading.value, null)
  assert.deepEqual([f.meter.contextTokens.value, f.meter.contextStale.value, f.meter.cacheTtlMs.value], [1200, true, 300_000])
})

test('a Claude run applies a valid override and clearing restores the session window', () => {
  let state = createCodexContext({ engine: 'claude' })
  for (const e of C.measuredTurn('sess-1', C.C2, C.live)) state = foldCodexContext(state, e)
  const live = reactive({ codexContext: state, contextTokens: C.C2.tokens, contextStale: false, model: C.OPUS })
  const f = fixture({ run: { engine: 'claude', model: C.OPUS }, pick: { engine: 'claude', model: 'opus', accountId: null }, live })
  const shown = () => [f.meter.claudeLimit.value.limit, f.meter.claudeLimit.value.source]
  assert.equal(f.meter.codexReading.value, null)
  assert.deepEqual(shown(), [400_000, 'session'])
  f.core.appSettings.settings.context_limit_override = '300000'
  assert.deepEqual(shown(), [300_000, 'override'])
  for (const ignored of ['', '0', '-5', '1.5', 'abc']) {
    f.core.appSettings.settings.context_limit_override = ignored
    assert.deepEqual(shown(), [400_000, 'session'], JSON.stringify(ignored))
  }
  // Before a record, or after the run's model changed, the [1m] pick drives the labelled estimate.
  f.selection.value = { ...f.selection.value, model: 'opus[1m]' }
  live.codexContext = foldCodexContext(live.codexContext, C.init('sess-1', C.SONNET))
  live.model = C.SONNET
  assert.deepEqual(shown(), [1_000_000, 'estimate'])
  assert.deepEqual(f.calls, [])
})

test('a reopened Claude tail without an init keeps its window when the preamble names the starting model', () => {
  // The run started on Sonnet (the log preamble), moved to Opus, and its tail lost the Opus init.
  const f = fixture({ run: { engine: 'claude', model: C.SONNET }, pick: { engine: 'claude', model: 'opus', accountId: null } })
  f.log.viewingLogRunId.value = 'r1'
  const tail = [C.usage('m-o', C.C3.tokens), C.result(), C.record(C.C3)]
  const parsed = parseStreamLogWindow(tail.map((e) => JSON.stringify(e)), { seedModel: C.SONNET, contextSelection: { engine: 'claude' } })
  f.log.historyModel.value = parsed.model
  f.core.codexHistory.state.value = parsed.codexContext
  assert.equal(parsed.model, C.SONNET)
  assert.deepEqual([f.meter.claudeLimit.value.limit, f.meter.claudeLimit.value.source], [1_000_000, 'session'])
})

test('a Claude live copy seeded from a compacted tail reads the record fresh and scopes by the newest reply', () => {
  // The copy holds the tail's state (as live paging merges it) and the meter's stale post_tokens figure.
  const tail = [C.record(C.C2), C.usage('m-s', C.C4.tokens, C.SONNET), C.result(), C.compact(C.POST_COMPACT), C.compactResult(),
    C.record(C.C4, { totalTokens: C.MEASURED })]
  const state = parseStreamLogWindow(tail.map((e) => JSON.stringify(e)), { contextSelection: { engine: 'claude' } }).codexContext
  const live = reactive({ codexContext: state, contextTokens: C.POST_COMPACT, contextStale: true, model: null })
  const f = fixture({ run: { engine: 'claude', model: C.OPUS }, pick: { engine: 'claude', model: 'opus', accountId: null }, live })
  assert.deepEqual([f.meter.contextTokens.value, f.meter.contextStale.value], [C.MEASURED, false])
  assert.deepEqual([f.meter.claudeLimit.value.limit, f.meter.claudeLimit.value.source], [200_000, 'session'])
  // The next reply measures again.
  live.codexContext = foldCodexContext(live.codexContext, C.usage('m-n', 30_000, C.SONNET))
  Object.assign(live, { contextTokens: 30_000, contextStale: false })
  assert.deepEqual([f.meter.contextTokens.value, f.meter.contextStale.value], [30_000, false])
  // Without the Sonnet record, the late Opus window does not apply to the Sonnet run.
  const early = parseStreamLogWindow(tail.slice(0, 3).map((e) => JSON.stringify(e)), { contextSelection: { engine: 'claude' } }).codexContext
  live.codexContext = early
  assert.deepEqual([f.meter.claudeLimit.value.limit, f.meter.claudeLimit.value.source], [200_000, 'estimate'])
})

test('a reopened Claude run shows the measurement after /compact until a live init names another model', () => {
  const live = reactive({ codexContext: createCodexContext({ engine: 'claude' }), contextTokens: 0, contextStale: false, model: null })
  const f = fixture({ run: { engine: 'claude', model: C.OPUS }, pick: { engine: 'claude', model: 'opus', accountId: null }, live })
  const log = [...C.measuredTurn('sess-1', C.C2), C.compact(C.POST_COMPACT), C.compactResult(), C.record(C.C2, { totalTokens: C.MEASURED })]
  const parsed = parseStreamLogWindow(log.map((e) => JSON.stringify(e)), { contextSelection: { engine: 'claude' } })
  f.log.viewingLogRunId.value = 'r1'
  f.core.codexHistory.state.value = parsed.codexContext
  f.log.historyContextTokens.value = parsed.contextTokens
  f.log.historyContextStale.value = parsed.contextStale
  assert.deepEqual([f.meter.contextTokens.value, f.meter.contextStale.value], [C.MEASURED, false])
  live.codexContext = foldCodexContext(live.codexContext, C.init('sess-1', C.SONNET))
  live.model = C.SONNET
  assert.deepEqual([f.meter.contextTokens.value, f.meter.contextStale.value], [C.POST_COMPACT, true])
})

test('a tail that starts at /compact shows its measurement only on the model the live session reports', () => {
  // The paged tail holds no init and no reply; its record names Sonnet.
  const tail = [C.compact(C.POST_COMPACT), C.compactResult(), C.record(C.C4, { totalTokens: C.MEASURED })]
  const parsed = parseStreamLogWindow(tail.map((e) => JSON.stringify(e)), { contextSelection: { engine: 'claude' } })
  // The live session names Opus from an init entry its context state did not fold (paged in).
  const live = reactive({ codexContext: createCodexContext({ engine: 'claude' }), contextTokens: 0, contextStale: false, model: C.OPUS })
  const f = fixture({ run: { engine: 'claude', model: C.OPUS }, pick: { engine: 'claude', model: 'opus', accountId: null }, live })
  f.log.viewingLogRunId.value = 'r1'
  f.core.codexHistory.state.value = parsed.codexContext
  f.log.historyContextTokens.value = parsed.contextTokens
  f.log.historyContextStale.value = parsed.contextStale
  assert.deepEqual([f.meter.contextTokens.value, f.meter.contextStale.value], [C.POST_COMPACT, true])
  assert.deepEqual([f.meter.claudeLimit.value.limit, f.meter.claudeLimit.value.source], [200_000, 'estimate'])
  // With no conflicting model the tail keeps its measurement.
  live.model = C.SONNET
  assert.deepEqual([f.meter.contextTokens.value, f.meter.contextStale.value], [C.MEASURED, false])
  live.model = null
  assert.deepEqual([f.meter.contextTokens.value, f.meter.contextStale.value], [C.MEASURED, false])
})
