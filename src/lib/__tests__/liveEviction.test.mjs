// Unit tests for lib/liveEviction.ts: which finished in-memory sessions the
// liveRuns store reclaims (an unread one only loses its transcript), the raw
// output trim, and the transcript reset on Claude and Codex session fixtures.
// Run: node --test src/lib/__tests__/liveEviction.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// streamEvents.ts / codexContext.ts import siblings without an extension (Vite
// style); resolve those to `.ts` so Node's type stripping can load them.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const {
  MAX_OUTPUT_LINES, OUTPUT_TRIM_SLACK, planEviction, trimOutputLines, transcriptReset, droppedViewReload,
} = await import('../liveEviction.ts')
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')
const { createCodexContext, foldCodexContext } = await import('../codexContext.ts')

/** A finished, read session holding its transcript, touched at `touched`. */
const view = (runId, touched, fields = {}) => ({
  runId, status: 'done', pendingPermissions: 0, unread: false, subscribed: false, backendLive: false,
  dropped: false, onScreen: false, touched, ...fields,
})
const sorted = (plan) => ({ drop: [...plan.drop].sort(), discard: [...plan.discard].sort() })

test('7 unread finished runs: the 2 oldest lose their transcript, none is discarded', () => {
  const views = [3, 1, 7, 5, 2, 6, 4].map((n) => view(`r${n}`, n, { unread: true }))
  assert.deepEqual(sorted(planEviction(views, 5)), { drop: ['r1', 'r2'], discard: [] })
})

test('read and unread share one LRU: the oldest read is discarded, the oldest unread dropped', () => {
  const views = [
    view('read-1', 1), view('unread-2', 2, { unread: true }),
    view('read-3', 3), view('read-4', 4), view('read-5', 5),
    view('unread-6', 6, { unread: true }), view('unread-7', 7, { unread: true }),
  ]
  assert.deepEqual(sorted(planEviction(views, 5)), { drop: ['unread-2'], discard: ['read-1'] })
})

test('each guard alone keeps the oldest session, read or unread', () => {
  const guards = {
    running: { status: 'running' },
    permission: { pendingPermissions: 1 },
    subscribed: { subscribed: true },
    backendLive: { backendLive: true },
    onScreen: { onScreen: true },
  }
  for (const [name, guard] of Object.entries(guards)) {
    for (const unread of [false, true]) {
      const views = [view('old', 0, { unread, ...guard }), ...[1, 2, 3, 4, 5, 6].map((n) => view(`r${n}`, n))]
      const plan = planEviction(views, 5)
      assert.ok(!plan.drop.includes('old') && !plan.discard.includes('old'), `${name}, unread ${unread}`)
      assert.deepEqual(sorted(plan), { drop: [], discard: ['r1'] }, `${name}: counts only the others`)
    }
  }
})

test('a dropped unread session is never picked again and does not count toward the cap', () => {
  const views = [
    ...[1, 2, 3].map((n) => view(`dropped-${n}`, n, { unread: true, dropped: true })),
    ...[4, 5, 6, 7, 8, 9].map((n) => view(`r${n}`, n, { unread: true })),
  ]
  assert.deepEqual(sorted(planEviction(views, 5)), { drop: ['r4'], discard: [] })
})

test('a run view leaving the session lets the next pass release it', () => {
  const views = [view('shown', 0, { unread: true, onScreen: true }), ...[1, 2, 3, 4, 5, 6].map((n) => view(`r${n}`, n, { unread: true }))]
  assert.deepEqual(sorted(planEviction(views, 5)), { drop: ['r1'], discard: [] }, 'on screen: kept, not counted')
  views[0].onScreen = false
  assert.deepEqual(sorted(planEviction(views, 5)), { drop: ['r1', 'shown'], discard: [] }, 'left: the oldest again')
})

test('a dropped session read since is discarded even under the cap, unless guarded', () => {
  assert.deepEqual(planEviction([view('d', 1, { dropped: true })], 5), { drop: [], discard: ['d'] })
  assert.deepEqual(planEviction([view('d', 1, { dropped: true, subscribed: true })], 5), { drop: [], discard: [] })
  assert.deepEqual(planEviction([view('d', 1, { dropped: true, status: 'running' })], 5), { drop: [], discard: [] })
  // Opened from its log (on screen) and read: it holds nothing, so it goes.
  assert.deepEqual(planEviction([view('d', 1, { dropped: true, onScreen: true })], 5), { drop: [], discard: ['d'] })
})

test('at or under the cap nothing is reclaimed', () => {
  const views = [1, 2, 3, 4, 5].map((n) => view(`r${n}`, n, { unread: n % 2 === 0 }))
  assert.deepEqual(planEviction(views, 5), { drop: [], discard: [] })
  assert.deepEqual(planEviction([], 5), { drop: [], discard: [] })
})

test('raw output is trimmed by a new array of the newest lines; the input is never spliced', () => {
  assert.equal(MAX_OUTPUT_LINES, 2000)
  assert.equal(OUTPUT_TRIM_SLACK, 500)
  const lines = (n) => Array.from({ length: n }, (_, i) => ({ text: `line ${i}`, isStderr: false }))
  assert.equal(trimOutputLines(lines(2500)), null, 'within the slack')
  const input = lines(2501)
  const kept = trimOutputLines(input)
  assert.notEqual(kept, input)
  assert.equal(kept.length, 2000)
  assert.deepEqual(kept, input.slice(501))
  assert.equal(kept[0].text, 'line 501')
  assert.equal(input.length, 2501, 'input untouched')
})

// Session-shaped fixtures, one per engine, built the way the store builds them.
const se = (event) => ({ type: 'stream_event', event, parent_tool_use_id: null })
const claudeEvents = [
  { type: 'system', subtype: 'init', session_id: 'fixture-claude', model: 'claude-opus-5-5', cwd: '/w', tools: ['Bash'] },
  se({ type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }),
  se({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: 'Look' } }),
  { type: 'assistant', message: { id: 'm1', role: 'assistant', content: [{ type: 'tool_use', id: 't1', name: 'Bash', input: { command: 'ls' } }] } },
  { type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 't1', content: 'a.txt\n', is_error: false }] } },
  { type: 'result', subtype: 'success', num_turns: 1, total_cost_usd: 0.1, usage: { input_tokens: 10, output_tokens: 5 } },
]
const codexCtx = { account: 'acct-a', thread: 'fixture-thread', stream: 'stream-1', model: 'gpt-6.2-sol' }
const codexEvents = [
  { type: 'system', subtype: 'init', session_id: codexCtx.thread, model: codexCtx.model, contextStreamId: codexCtx.stream },
  { type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: 'c1', name: 'Bash', input: { command: 'ls' } }] } },
  { type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 'c1', content: 'a.txt\n', is_error: false }] } },
  { type: 'assistant', message: { id: 'codex-1', role: 'assistant', content: [{ type: 'text', text: 'Done.' }] } },
  {
    type: 'context_usage', engine: 'codex', accountId: codexCtx.account, threadId: codexCtx.thread, model: codexCtx.model,
    streamId: codexCtx.stream, seq: 2, turnId: 'turn-1', phase: 'sample', totalTokens: 112660, maxTokens: 475000,
  },
  { type: 'result', subtype: 'success', num_turns: 1, model: codexCtx.model },
]

function session(engine, events) {
  const state = createStreamState()
  let codexContext = createCodexContext({ engine, accountId: engine === 'codex' ? codexCtx.account : undefined })
  for (const e of events) {
    applyStreamEvent(state, e)
    codexContext = foldCodexContext(codexContext, e)
  }
  return {
    runId: `run-${engine}`, projectId: 'proj', entries: state.entries,
    outputLines: events.map((e) => ({ text: JSON.stringify(e), isStderr: false })),
    hasStreamEvents: true, status: 'done', sessionId: events[0].session_id, model: events[0].model,
    allowedTools: ['Bash'], endReason: 'quota', codexContext, paging: { firstSeq: 0, complete: true }, entriesDropped: false,
  }
}

test('dropping a transcript clears only the entries (the store swaps raw output), on Claude and Codex sessions alike', () => {
  assert.deepEqual(Object.keys(transcriptReset(true)).sort(), ['entries', 'entriesDropped'])
  for (const [engine, events] of [['claude', claudeEvents], ['codex', codexEvents]]) {
    const s = session(engine, events)
    assert.ok(s.entries.some((e) => e.kind === 'tool'), `${engine}: the fixture holds a transcript`)
    const before = structuredClone(s)
    Object.assign(s, transcriptReset(true))
    assert.deepEqual(s.entries, [], engine)
    assert.equal(s.entriesDropped, true, engine)
    const kept = ['codexContext', 'model', 'sessionId', 'status', 'endReason', 'allowedTools', 'runId', 'projectId', 'hasStreamEvents', 'paging']
    for (const key of kept) {
      assert.deepEqual(s[key], before[key], `${engine}: ${key} kept`)
    }
  }
  // The Codex fixture carries a measured context the drop must keep (R5b).
  const codex = session('codex', codexEvents)
  assert.equal(codex.codexContext.engine, 'codex')
  Object.assign(codex, transcriptReset(true))
  assert.equal(codex.codexContext.engine, 'codex')
})

test('a revive starts a clean copy that joins the log tail', () => {
  assert.deepEqual(transcriptReset(false), { entries: [], entriesDropped: false, hasStreamEvents: false, paging: null })
})

test('the run view goes live again when a turn revives the released run it shows', () => {
  assert.equal(droppedViewReload('X', null, 'X', true), null, 'opened from the log: already there')
  assert.equal(droppedViewReload(null, 'X', 'X', true), 'X', 'revived while on screen')
  assert.equal(droppedViewReload(null, 'X', 'Y', true), null, 'switched to another run')
  assert.equal(droppedViewReload(null, 'X', 'X', false), null, 'discarded, not revived')
  assert.equal(droppedViewReload(null, null, 'X', true), null, 'nothing changed')
})
