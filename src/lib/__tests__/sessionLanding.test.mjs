// Where a reopened session lands: the old reading spot only when the reader
// left it at most 30 min ago, nothing new arrived since (same tail mark) and
// the run is not waiting on a permission / question; otherwise the latest
// output. The tail mark must be the same whether the entries were built live
// or re-read from the log, for Claude and for Codex runs alike.
// Run: node --test src/lib/__tests__/sessionLanding.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// streamEvents.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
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
const { applyStreamEvent, createStreamState, parseStreamLogWindow } = await import('../streamEvents.ts')
const { applyPromptEcho } = await import('../promptEcho.ts')
const { RETURN_WINDOW_MS, TAIL_SIZE, shouldReturn, tailMark } = await import('../sessionLanding.ts')

const NOW = 1_800_000_000_000
const MIN = 60_000
const base = { leftAt: NOW - 2 * MIN, leftTail: 'u:1|a:2', tail: 'u:1|a:2', waiting: false, now: NOW }

test('returns to the old spot when left a moment ago with nothing new', () => {
  assert.equal(RETURN_WINDOW_MS, 30 * MIN)
  assert.equal(shouldReturn(base), true)
})

test('the 30 min window: exactly 30 min still returns, 1 ms more does not', () => {
  assert.equal(shouldReturn({ ...base, leftAt: NOW - 30 * MIN }), true)
  assert.equal(shouldReturn({ ...base, leftAt: NOW - 30 * MIN - 1 }), false)
  assert.equal(shouldReturn({ ...base, leftAt: NOW - 31 * MIN }), false)
})

test('a leave time in the future (clock moved back) or missing does not return', () => {
  assert.equal(shouldReturn({ ...base, leftAt: NOW + 1 }), false)
  assert.equal(shouldReturn({ ...base, leftAt: undefined }), false)
  assert.equal(shouldReturn({ ...base, leftAt: Number.NaN }), false)
})

test('a run waiting on a permission / question opens at the latest output', () => {
  assert.equal(shouldReturn({ ...base, waiting: true }), false)
})

test('a different or unknown tail opens at the latest output', () => {
  assert.equal(shouldReturn({ ...base, tail: 'u:1|a:3' }), false)
  assert.equal(shouldReturn({ ...base, tail: null }), false)
  assert.equal(shouldReturn({ ...base, leftTail: null }), false)
  assert.equal(shouldReturn({ ...base, leftTail: undefined }), false)
  assert.equal(shouldReturn({ ...base, tail: null, leftTail: null }), false)
})

// --- tailMark: live vs log -------------------------------------------------

const se = (event, parent = null) => ({ type: 'stream_event', event, parent_tool_use_id: parent })
const prompt = (text) => ({ type: 'user', message: { role: 'user', content: text } })
const use = (id, name, input, parent = null) => ({
  type: 'assistant',
  parent_tool_use_id: parent,
  message: { role: 'assistant', content: [{ type: 'tool_use', id, name, input }] },
})
const toolResult = (id, content) => ({
  type: 'user',
  message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content, is_error: false }] },
})
const say = (mid, text, parent = null) => ({
  type: 'assistant',
  parent_tool_use_id: parent,
  message: { id: mid, role: 'assistant', content: [{ type: 'text', text }] },
})
const deltas = (index, parts) => [
  se({ type: 'content_block_start', index, content_block: { type: 'text', text: '' } }),
  ...parts.map((text) => se({ type: 'content_block_delta', index, delta: { type: 'text_delta', text } })),
]

// One Claude turn as the SDK streams it: a prompt, streamed text settled by the
// final assistant message, a tool call with its result, a subagent's work
// inside an Agent call, then the result.
const claudeTurn = [
  { type: 'system', subtype: 'init', session_id: 's-claude', model: 'claude-opus', cwd: '/w', tools: ['Bash', 'Task'] },
  prompt('Fix the "flaky" test'),
  ...deltas(0, ['Look', 'ing']),
  say('msg_01A', 'Looking'),
  use('toolu_01Bash', 'Bash', { command: 'pnpm test' }),
  toolResult('toolu_01Bash', 'ok'),
  use('toolu_01Agent', 'Task', { description: 'check', prompt: 'Check it' }),
  say('msg_sub', 'Sub-agent note', 'toolu_01Agent'),
  use('toolu_sub1', 'Read', { file_path: '/w/a' }, 'toolu_01Agent'),
  toolResult('toolu_sub1', 'a'),
  toolResult('toolu_01Agent', 'done'),
  ...deltas(1, ['Fix', 'ed']),
  say('msg_01B', 'Fixed'),
  { type: 'result', subtype: 'success', result: 'Fixed', num_turns: 3, total_cost_usd: 0.01 },
]

// The same shape the Codex sidecar emits (sidecar-codex/test-items.mjs): its
// own stable item ids (`c1`, `plan-0`) for tools and `codex-1` for the text.
const codexTurn = [
  { type: 'system', subtype: 'init', session_id: 'fixture-thread', model: 'gpt-5', cwd: '/w', tools: ['Bash'] },
  prompt('List the files'),
  se({ type: 'content_block_start', index: 0, content_block: { type: 'thinking', thinking: '' } }),
  se({ type: 'content_block_delta', index: 0, delta: { type: 'thinking_delta', thinking: 'Look' } }),
  { type: 'assistant', message: { role: 'assistant', content: [{ type: 'thinking', thinking: 'Look around' }] } },
  use('c1', 'Bash', { command: 'ls', description: 'ls' }),
  toolResult('c1', 'a.txt\n'),
  use('plan-0', 'TodoWrite', { todos: [{ content: 'Read', status: 'completed', activeForm: 'Read' }] }),
  toolResult('plan-0', 'Plan updated.'),
  { type: 'system', subtype: 'api_retry', attempt: 1, max_retries: 5, retry_delay_ms: 0, error_status: 502, error: 'x' },
  ...deltas(1, ['Hel', 'lo']),
  say('codex-1', 'Hello'),
  { type: 'result', subtype: 'success', num_turns: 1, model: 'gpt-5' },
]

// Live: this window pushed the prompt itself (untrimmed, echo pending), then
// every event arrives through the prompt-echo path as in the live store.
function liveEntries(events, typed) {
  const state = createStreamState()
  for (const e of events) {
    if (e.type === 'user' && typeof e.message.content === 'string') {
      state.entries.push({ kind: 'user', text: typed, echoPending: true, at: Date.now() })
    }
    applyPromptEcho(state, e)
  }
  return state.entries
}

// Log: what a reload / History re-reads. The log keeps no partial deltas and
// carries the app's own stderr lines between sessions.
function logEntries(events) {
  const lines = events.filter((e) => e.type !== 'stream_event').map((e) => JSON.stringify(e))
  lines.push('[stderr] --- session ended ---')
  return parseStreamLogWindow(lines).entries
}

test('Claude: the tail mark built live equals the one re-read from the log', () => {
  const live = tailMark(liveEntries(claudeTurn, '  Fix the "flaky" test\n'))
  const log = tailMark(logEntries(claudeTurn))
  assert.ok(live)
  assert.equal(live, log)
  // Prompt, text, both main-thread tools (ids kept), final text; the subagent's work is not marked.
  assert.match(live, /^u:[^|]+\|a:[^|]+\|t:toolu_01Bash:1\|t:toolu_01Agent:1\|a:[^|]+$/)
})

test('Codex: the tail mark built live equals the one re-read from the log (tool ids kept)', () => {
  const live = tailMark(liveEntries(codexTurn, 'List the files '))
  const log = tailMark(logEntries(codexTurn))
  assert.ok(live)
  assert.equal(live, log)
  assert.match(live, /^u:[^|]+\|t:c1:1\|t:plan-0:1\|a:[^|]+$/)
})

test('a new entry after leaving changes the mark', () => {
  const before = tailMark(logEntries(claudeTurn))
  const after = tailMark(logEntries([...claudeTurn, prompt('One more thing')]))
  assert.notEqual(before, after)
  const codexBefore = tailMark(logEntries(codexTurn))
  const codexAfter = tailMark(logEntries([...codexTurn, say('codex-2', 'And more')]))
  assert.notEqual(codexBefore, codexAfter)
})

test('a tool result arriving after leaving changes the mark', () => {
  const pending = codexTurn.slice(0, 6)
  const done = codexTurn.slice(0, 7)
  assert.notEqual(tailMark(logEntries(pending)), tailMark(logEntries(done)))
})

test('a text still streaming differs from its settled form', () => {
  const state = createStreamState()
  for (const e of claudeTurn.slice(0, 4)) applyStreamEvent(state, e)
  const midStream = tailMark(state.entries)
  applyStreamEvent(state, claudeTurn[4])
  assert.notEqual(midStream, tailMark(state.entries))
})

test('subagent entries and log / error / system lines do not count', () => {
  const main = [
    { kind: 'user', text: 'Go' },
    { kind: 'text', text: 'Done' },
  ]
  const noisy = [
    { kind: 'system', model: 'm' },
    { kind: 'user', text: 'Go' },
    { kind: 'text', text: 'Sub', sub: true, parent: 'toolu_x' },
    { kind: 'tool', id: 'toolu_s', name: 'Read', input: {}, sub: true, parent: 'toolu_x' },
    { kind: 'text', text: 'Done' },
    { kind: 'log', level: 'info', text: '--- resumed ---' },
    { kind: 'error', text: 'live-only error' },
    { kind: 'thinking', text: 'hmm' },
    { kind: 'result', text: 'Done', is_error: false },
  ]
  assert.equal(tailMark(noisy), tailMark(main))
})

test('nothing to mark gives null', () => {
  assert.equal(tailMark([]), null)
  assert.equal(tailMark([{ kind: 'system' }, { kind: 'log', level: 'info', text: 'x' }]), null)
  assert.equal(tailMark([{ kind: 'text', text: '   ' }, { kind: 'user', text: '\n' }]), null)
})

test('only the last TAIL_SIZE marked entries count', () => {
  assert.equal(TAIL_SIZE, 5)
  const tail = [1, 2, 3, 4, 5].map((n) => ({ kind: 'text', text: `t${n}` }))
  assert.equal(tailMark([{ kind: 'user', text: 'early' }, ...tail]), tailMark(tail))
  assert.equal(tailMark(tail).split('|').length, TAIL_SIZE)
  assert.notEqual(tailMark([...tail.slice(1), { kind: 'text', text: 't6' }]), tailMark(tail))
})

test('the mark carries no timestamps', () => {
  const a = [{ kind: 'user', text: 'Go', at: 1 }, { kind: 'tool', id: 'c1', name: 'Bash', input: {}, startedAt: 1, endedAt: 2, result: { content: 'x', is_error: false } }]
  const b = [{ kind: 'user', text: 'Go', at: 9 }, { kind: 'tool', id: 'c1', name: 'Bash', input: {}, startedAt: 7, endedAt: 8, result: { content: 'x', is_error: false } }]
  assert.equal(tailMark(a), tailMark(b))
})
