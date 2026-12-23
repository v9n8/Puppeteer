// Unit tests for dropping the error line that repeats a failed result of the
// same turn (Claude's SDK re-throws the result on stderr after it; Codex sends
// `_puppeteer_error` before it), and for the Codex error code on results.
// Fixtures keep only the shapes of real run logs.
// Run: node --test src/lib/__tests__/streamErrorDedupe.test.mjs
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
const { applyStreamEvent, createStreamState, parseStreamLogWindow, pushStderrLine } = await import('../streamEvents.ts')
const { errorKey } = await import('../streamErrorDedupe.ts')

const SDK = 'Error: Claude Code returned an error result: '
const FRAMES = '\n    at Yy.readMessages (file:///x/sdk.mjs:1:1)\n    at process.processTicksAndRejections (node:internal/process/task_queues:1:1)'
const EDE = '[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=null'
const NET = "API Error: Can't reach the API server — check your internet or DNS (ENOTFOUND)"
const RESUMED = '--- resumed session s1 at 2026-12-02T13:32:06+00:00 ---'

const line = (o) => JSON.stringify(o)
const userLine = (text) => line({ type: 'user', message: { role: 'user', content: text } })
const textLine = (text) => line({ type: 'assistant', message: { content: [{ type: 'text', text }] } })
const toolUse = (id) => ({ type: 'assistant', message: { content: [{ type: 'tool_use', id, name: 'Read', input: {} }] } })
const okResult = { type: 'result', subtype: 'success', is_error: false, result: 'done' }
const edeResult = { type: 'result', subtype: 'error_during_execution', is_error: true, errors: [EDE] }
const codexFailed = (errors, info) => ({
  type: 'result', subtype: 'error_during_execution', is_error: true, errors,
  ...(info === undefined ? {} : { codex_error_info: info }),
})
const kinds = (entries) => entries.map((e) => e.kind)
const errors = (entries) => entries.filter((e) => e.kind === 'error').map((e) => e.text)

// ── Saved-log parse path ─────────────────────────────────────────────────────

test('a Claude SDK line repeating an ede result after it is dropped, its stack frames too', () => {
  const lines = [userLine('go'), line(edeResult), `[stderr] ${SDK}${EDE}`, ...FRAMES.split('\n').filter(Boolean)]
  const { entries } = parseStreamLogWindow(lines)
  assert.deepEqual(kinds(entries), ['user', 'result'])
  assert.equal(entries[1].text, EDE)
  assert.equal(entries[1].is_error, true)
})

test('the bare SDK line (no "Error: " prefix) repeating an ede result after it is dropped', () => {
  const lines = [userLine('go'), line(edeResult), `[stderr] Claude Code returned an error result: ${EDE}`]
  const { entries } = parseStreamLogWindow(lines)
  assert.deepEqual(kinds(entries), ['user', 'result'])
})

test('an ENOTFOUND result blanked by its synthetic text still drops the SDK line repeating it', () => {
  const lines = [
    userLine('go'),
    textLine(NET),
    line({ type: 'result', subtype: 'success', is_error: true, result: NET }),
    `[stderr] ${SDK}${NET}`,
  ]
  const { entries } = parseStreamLogWindow(lines)
  assert.deepEqual(kinds(entries), ['user', 'text', 'result'])
  assert.equal(entries[2].text, '')
})

test('a Codex error line before the failed result repeating it is removed when the result lands', () => {
  const lines = [userLine('go'), '[stderr] stream disconnected before completion', line(codexFailed(['stream disconnected before completion']))]
  const { entries } = parseStreamLogWindow(lines)
  assert.deepEqual(kinds(entries), ['user', 'result'])
  assert.equal(entries[1].text, 'stream disconnected before completion')
})

test('an error with different text is kept, after a failed result and after a successful one', () => {
  const failed = parseStreamLogWindow([userLine('go'), line(edeResult), '[stderr] something else broke'])
  assert.deepEqual(errors(failed.entries), ['something else broke'])
  const ok = parseStreamLogWindow([userLine('go'), line(okResult), '[stderr] Claude Code process exited with code 1'])
  assert.deepEqual(errors(ok.entries), ['Claude Code process exited with code 1'])
})

test('an error line matching a successful result text is kept: only failed results drop repeats', () => {
  const { entries } = parseStreamLogWindow([userLine('go'), line(okResult), '[stderr] done'])
  assert.deepEqual(errors(entries), ['done'])
})

test('an error of an earlier turn is kept when the next turn fails with the same text', () => {
  const lines = [
    userLine('one'), '[stderr] stream disconnected', line(okResult),
    userLine('two'), line(codexFailed(['stream disconnected'])), '[stderr] stream disconnected',
  ]
  const { entries } = parseStreamLogWindow(lines)
  assert.deepEqual(kinds(entries), ['user', 'error', 'result', 'user', 'result'])
})

test('"; " joined and newline joined reasons, and whitespace differences, match', () => {
  const joined = parseStreamLogWindow([userLine('go'), line(codexFailed(['first reason', 'second reason'])), `[stderr] ${SDK}first reason;  second   reason`])
  assert.deepEqual(kinds(joined.entries), ['user', 'result'])
  assert.equal(joined.entries[1].text, 'first reason\nsecond reason')
  assert.equal(errorKey('a; b'), errorKey('a\nb'))
  assert.equal(errorKey('  a \t b  '), errorKey('a b'))
  assert.equal(errorKey(`${SDK}a${FRAMES}`), 'a')
})

test('a multi-line failed result matches its SDK line on every line, not just the first', () => {
  const text = 'API Error: 500\n{"type":"error"}'
  const same = parseStreamLogWindow([userLine('go'), line({ type: 'result', is_error: true, result: text })])
  pushStderrLine(same.entries, `${SDK}${text}${FRAMES}`)
  assert.deepEqual(kinds(same.entries), ['user', 'result'])
  const other = parseStreamLogWindow([userLine('go'), line({ type: 'result', is_error: true, result: 'API Error: 500' })])
  pushStderrLine(other.entries, `${SDK}${text}${FRAMES}`)
  assert.deepEqual(kinds(other.entries), ['user', 'result', 'error'])
})

// A saved log holds a multi-line reason as `[stderr] <first line>` plus bare
// lines the parser skips, so its error entry has the first line only.
test('a saved log keeps no repeat of a multi-line reason split over log lines, in either order', () => {
  const reason = 'stream error: unexpected status 500\nInternal server error'
  const codex = parseStreamLogWindow([userLine('go'), ...`[stderr] ${reason}`.split('\n'), line(codexFailed([reason]))])
  assert.deepEqual(kinds(codex.entries), ['user', 'result'])
  const claude = parseStreamLogWindow([
    userLine('go'),
    line({ type: 'result', subtype: 'success', is_error: true, result: reason }),
    ...`[stderr] ${SDK}${reason}${FRAMES}`.split('\n'),
  ])
  assert.deepEqual(kinds(claude.entries), ['user', 'result'])
})

test('a first line that differs from the failed result\'s first line is kept', () => {
  const reason = 'stream error: unexpected status 500\nInternal server error'
  const { entries } = parseStreamLogWindow([userLine('go'), '[stderr] Internal server error', line(codexFailed([reason]))])
  assert.deepEqual(kinds(entries), ['user', 'error', 'result'])
})

test('an empty error never matches an empty failed result', () => {
  const { entries } = parseStreamLogWindow([userLine('go'), line(codexFailed([])), '[stderr]  '])
  assert.deepEqual(kinds(entries), ['user', 'result', 'error'])
})

test('a session mark next to a failed result is kept unchanged', () => {
  const lines = [userLine('go'), line(edeResult), `[stderr] ${SDK}${EDE}`, `[stderr] ${RESUMED}`]
  const { entries } = parseStreamLogWindow(lines)
  assert.deepEqual(entries.slice(1).map((e) => e.kind), ['result', 'log'])
  assert.deepEqual(entries[2], { kind: 'log', level: 'info', text: RESUMED, mark: true })
})

// ── Codex error code ─────────────────────────────────────────────────────────

test('a Codex result keeps its error code: a bare string, the key of a one-key object, none without it', () => {
  const code = (info) => parseStreamLogWindow([line(codexFailed(['x'], info))]).entries[0].error_code
  assert.equal(code('usageLimitExceeded'), 'usageLimitExceeded')
  assert.equal(code({ httpConnectionFailed: { httpStatusCode: 502 } }), 'httpConnectionFailed')
  assert.equal(code(undefined), undefined)
  assert.equal(code(null), undefined)
  const claude = parseStreamLogWindow([line(edeResult)]).entries[0]
  assert.equal('error_code' in claude, false)
})

// ── Shared primitives the live store calls, both arrival orders ──────────────

test('live: an SDK line arriving after its result is not pushed', () => {
  const state = createStreamState()
  applyStreamEvent(state, { type: 'user', message: { role: 'user', content: 'go' } })
  applyStreamEvent(state, edeResult)
  pushStderrLine(state.entries, `${SDK}${EDE}${FRAMES}`)
  assert.deepEqual(kinds(state.entries), ['user', 'result'])
})

test('live: an SDK line pushed before its result is flushed is removed by the result', () => {
  const state = createStreamState()
  applyStreamEvent(state, { type: 'user', message: { role: 'user', content: 'go' } })
  pushStderrLine(state.entries, `${SDK}${EDE}${FRAMES}`)
  applyStreamEvent(state, edeResult)
  assert.deepEqual(kinds(state.entries), ['user', 'result'])
})

test('live: a session mark is pushed as a mark even right after a failed result', () => {
  const state = createStreamState()
  applyStreamEvent(state, edeResult)
  pushStderrLine(state.entries, RESUMED)
  assert.deepEqual(state.entries[1], { kind: 'log', level: 'info', text: RESUMED, mark: true })
})

test('removing a repeated error keeps the tool index pointing at its tool', () => {
  const state = createStreamState()
  applyStreamEvent(state, { type: 'user', message: { role: 'user', content: 'go' } })
  pushStderrLine(state.entries, 'stream disconnected')
  applyStreamEvent(state, toolUse('t1'))
  applyStreamEvent(state, codexFailed(['stream disconnected']))
  const at = state.toolIndex.get('t1')
  assert.equal(state.entries[at].kind, 'tool')
  assert.equal(state.entries[at].id, 't1')
  assert.deepEqual(kinds(state.entries), ['user', 'tool', 'result'])
})
