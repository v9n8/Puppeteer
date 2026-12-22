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
  codexReadingLabels, createCodexContext, foldCodexContext, mergeCodexHistory, reconcileCodexContext,
  resolveCodexReading, runContextSelection,
} = await import('../codexContext.ts')
const { formatTokensShort } = await import('../contextLimits.ts')
const { parseStreamLog } = await import('../streamEvents.ts')

// A Codex session synced from the CLI: its log is the converted rollout, then the reading of the
// rollout's last turn as a scope + sample pair. Same records as the Rust side writes
// (`src-tauri/src/commands/codex_sessions/rollout_reading_tests.rs`).
const SOL = 'gpt-6.2-sol'
const thread = 'th1'
const chat = [
  { type: 'user', message: { role: 'user', content: 'Build me a thing' } },
  { type: 'assistant', message: { role: 'assistant', content: [{ type: 'text', text: 'Sure' }] } },
]
const synced = ({ tokens = 103629, window = 475000, account = null, model = SOL } = {}) => {
  const base = {
    type: 'context_usage', engine: 'codex', accountId: account, threadId: thread, model,
    streamId: 'rollout:42', turnId: null,
  }
  return [
    { ...base, seq: 1, phase: 'scope', totalTokens: null, maxTokens: null },
    { ...base, seq: 2, phase: 'sample', totalTokens: tokens, maxTokens: window },
  ]
}
const live = (tokens, account = null) => [
  { type: 'system', subtype: 'init', session_id: thread, contextStreamId: 'live-1', model: SOL },
  { type: 'context_usage', engine: 'codex', accountId: account, threadId: thread, model: SOL, streamId: 'live-1',
    seq: 1, turnId: 't1', phase: 'scope', totalTokens: null, maxTokens: null },
  { type: 'context_usage', engine: 'codex', accountId: account, threadId: thread, model: SOL, streamId: 'live-1',
    seq: 2, turnId: 't1', phase: 'sample', totalTokens: tokens, maxTokens: 475000 },
]
const log = (...records) => records.flat().map((r) => JSON.stringify(r)).join('\n') + '\n'
const t = (key) => key

/** Desktop: the stored log read with the run's selection, then the meter's metadata. */
function desktop(text, { account = null, model, override } = {}) {
  const parsed = parseStreamLog(text, { contextSelection: runContextSelection({ engine: 'codex', codex_account_id: account }) })
  const state = reconcileCodexContext(parsed.codexContext, {
    engine: 'codex', accountId: account || undefined, threadId: thread, model,
  })
  return { parsed, state, reading: resolveCodexReading(state, { override }) }
}

test('a synced session shows the rollout reading as a session figure and keeps its chat', () => {
  const { parsed, reading } = desktop(log(chat, synced()))
  assert.equal(reading.tokens, 103629)
  assert.equal(reading.limit, 475000)
  assert.equal(reading.percent, 22)
  assert.equal(reading.source, 'session')
  const labels = codexReadingLabels(reading, t)
  assert.equal(labels.source, '')
  assert.equal(labels.used, formatTokensShort(103629))
  assert.equal(labels.limit, formatTokensShort(475000))
  assert.deepEqual(parsed.entries, parseStreamLog(log(chat)).entries)
})

test('the controller folds the same log to the same reading', () => {
  const selection = runContextSelection({ engine: 'codex', codex_account_id: null })
  const parsed = parseStreamLog(log(chat, synced()), { contextSelection: selection })
  const merged = mergeCodexHistory(parsed.codexContext, createCodexContext(selection))
  assert.deepEqual(resolveCodexReading(merged), desktop(log(chat, synced())).reading)
})

test('a partial reading shows what is known and unknown for the rest', () => {
  const tokensOnly = codexReadingLabels(desktop(log(chat, synced({ window: null }))).reading, t)
  assert.equal(tokensOnly.used, formatTokensShort(103629))
  assert.equal(tokensOnly.limit, 'run.infoBar.context.unknownLimit')
  // A window only, as after a compaction that followed the last measured turn.
  const windowOnly = desktop(log(chat, synced({ tokens: null }))).reading
  assert.equal(windowOnly.limit, 475000)
  assert.equal(windowOnly.tokens, null)
  assert.equal(codexReadingLabels(windowOnly, t).used, 'run.infoBar.context.unknownTokens')
})

test('the user override is still the ceiling', () => {
  const { reading } = desktop(log(chat, synced()), { override: 200000 })
  assert.equal(reading.limit, 200000)
  assert.equal(reading.source, 'override')
  assert.equal(reading.tokens, 103629)
})

test('a run of an account takes a reading of that account only', () => {
  assert.equal(desktop(log(chat, synced({ account: 'acc' })), { account: 'acc' }).reading.tokens, 103629)
  const other = desktop(log(chat, synced({ account: 'acc' })), { account: 'other' }).reading
  assert.equal(other.tokens, null)
  assert.equal(other.source, 'unknown')
})

test('a live turn of the resumed session replaces the synced reading, never the reverse', () => {
  assert.equal(desktop(log(chat, synced(), live(5000))).reading.tokens, 5000)
  assert.equal(desktop(log(chat, live(5000), synced())).reading.tokens, 5000)
  // Desktop: the stored log as history, the resumed run's stream as live state.
  const selection = runContextSelection({ engine: 'codex', codex_account_id: null })
  const { state } = desktop(log(chat, synced()))
  const stream = live(5000).reduce(foldCodexContext, createCodexContext(selection))
  assert.equal(resolveCodexReading(mergeCodexHistory(state, stream)).tokens, 5000)
})

test('the composer model picker on another model does not clear the reading', () => {
  const { state } = desktop(log(chat, synced()), { model: 'gpt-default' })
  const again = reconcileCodexContext(state, { model: 'gpt-default' })
  assert.equal(resolveCodexReading(again).tokens, 103629)
  const late = reconcileCodexContext(desktop(log(chat, synced())).state, { model: 'gpt-default' })
  assert.equal(resolveCodexReading(late).tokens, 103629)
})

test('a log without a reading stays unknown as before', () => {
  const { reading } = desktop(log(chat))
  assert.equal(reading.tokens, null)
  assert.equal(reading.limit, null)
  assert.equal(reading.source, 'unknown')
  const labels = codexReadingLabels(reading, t)
  assert.equal(labels.used, 'run.infoBar.context.unknownTokens')
  assert.equal(labels.limit, 'run.infoBar.context.unknownLimit')
})
