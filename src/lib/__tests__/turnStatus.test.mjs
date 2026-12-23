// Unit tests for lib/turnStatus.ts (the turn status bar's state and step list) and
// lib/stepMarks.ts (the log's step timestamps).
// Run: node --test src/lib/__tests__/turnStatus.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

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
const { lastTurn, stepKind, toolDetail, todoProgress, turnSteps, turnStatus, turnTodos } = await import('../turnStatus.ts')
const { applyStreamEvent, createStreamState, parseStreamLog } = await import('../streamEvents.ts')
const { applyStepMark } = await import('../stepMarks.ts')

const user = (text = 'go', extra = {}) => ({ kind: 'user', text, ...extra })
const tool = (name, input = {}, extra = {}) => ({ kind: 'tool', id: `${name}-${Math.random()}`, name, input, ...extra })
const ok = { content: 'ok', is_error: false }
const fail = { content: 'boom', is_error: true }
const result = (extra = {}) => ({ kind: 'result', text: '', is_error: false, ...extra })
const status = (o) => turnStatus({ entries: [], running: false, ...o })

test('none: no prompt yet, and loading wins over everything', () => {
  assert.deepEqual(status({}), { kind: 'none' })
  assert.deepEqual(status({ entries: [{ kind: 'system' }] }), { kind: 'none' })
  assert.deepEqual(status({ entries: [user()], loading: true }), { kind: 'loading' })
})

test('done: turn number, wall time and tokens of the turn', () => {
  const entries = [user(), result(), user(), tool('Read', {}, { result: ok }), result({ duration_ms: 6100, total_tokens: 3240 })]
  assert.deepEqual(status({ entries, runStatus: 'done' }), { kind: 'done', turn: 2, durationMs: 6100, tokens: 3240 })
  assert.deepEqual(status({ entries: [user(), result()], runStatus: 'done' }), { kind: 'done', turn: 1, durationMs: null, tokens: null })
})

test('the prompt\'s own turn number wins when the log has it', () => {
  assert.equal(lastTurn([user('a', { turn: 7 })]).turn, 7)
  assert.equal(lastTurn([user('a'), user('b')]).turn, 2)
  assert.equal(lastTurn([{ kind: 'text', text: 'x' }]), null)
})

test('tool: the running call, its input and start time', () => {
  const entries = [user(), tool('Bash', { command: 'pnpm   test auth' }, { startedAt: 1000, elapsedSecs: 42 })]
  assert.deepEqual(status({ entries, running: true }), {
    kind: 'tool', turn: 1, tool: 'Bash', detail: 'pnpm test auth', startedAt: 1000, elapsedSecs: 42,
  })
  // A finished call, then more thinking: not "in" the tool any more.
  const after = [user(), tool('Bash', { command: 'ls' }, { result: ok }), { kind: 'thinking', text: '…' }]
  assert.equal(status({ entries: after, running: true }).kind, 'thinking')
})

test('thinking: with and without an API retry', () => {
  assert.deepEqual(status({ entries: [user()], running: true }), { kind: 'thinking', turn: 1, retry: null })
  const retry = { kind: 'retry', attempt: 2, maxRetries: 5, delayMs: 8000, errorStatus: 529 }
  assert.deepEqual(status({ entries: [user()], running: true, liveStatus: retry }), {
    kind: 'thinking', turn: 1, retry: { attempt: 2, maxRetries: 5, delaySecs: 8 },
  })
  assert.equal(status({ entries: [user()], running: true, liveStatus: { kind: 'compacting' } }).retry, null)
})

test('permission: the pending request beats a running tool', () => {
  const entries = [user(), tool('Bash', { command: 'git push origin main' })]
  const pending = { toolName: 'Bash', toolInput: { command: 'git push origin main' } }
  assert.deepEqual(status({ entries, running: true, pending }), { kind: 'permission', turn: 1, detail: 'git push origin main' })
  assert.equal(status({ entries, running: true, pending: { toolName: 'mcp__x', toolInput: {} } }).detail, 'mcp__x')
})

test('question: the agent asks the user', () => {
  const pending = { toolName: 'AskUserQuestion', toolInput: { questions: [{ question: 'Which   database?' }] } }
  assert.deepEqual(status({ entries: [user()], running: true, pending }), { kind: 'question', turn: 1, text: 'Which database?' })
})

test('error: an error result, a stray error entry, or a failed run; raw text never shown', () => {
  // Unknown failures name no cause: the bar says just "Turn failed".
  assert.deepEqual(status({ entries: [user(), result({ is_error: true, text: 'API 529 Overloaded' })], runStatus: 'failed' }), {
    kind: 'error', turn: 1, titleKey: '',
  })
  assert.deepEqual(status({ entries: [user(), { kind: 'error', text: 'spawn failed' }], runStatus: 'failed' }), {
    kind: 'error', turn: 1, titleKey: '',
  })
  assert.deepEqual(status({ entries: [user()], runStatus: 'failed' }), { kind: 'error', turn: 1, titleKey: '' })
})

const EDE = '[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=tool_use'
const NETWORK = "API Error: Can't reach the API server — check your internet or DNS (ENOTFOUND)"
const frames = '\n    at Yy.readMessages (file:///x/sdk.mjs:155:125030)\n    at async Query.next (file:///x/sdk.mjs:1:2)'

test('error: a turn that was cut short reads as cancelled, not failed', () => {
  assert.deepEqual(status({ entries: [user(), result({ is_error: true, text: EDE })], runStatus: 'failed' }), { kind: 'cancelled', turn: 1 })
  const cut = { kind: 'turn_cut', reason: 'agent', at: '2026-12-23T13:48:00Z' }
  assert.deepEqual(status({ entries: [user(), result({ is_error: true, text: 'boom' }), cut], runStatus: 'done' }), { kind: 'cancelled', turn: 1 })
  // A mark of an earlier turn does not count.
  assert.equal(status({ entries: [user(), cut, user(), result({ is_error: true, text: 'boom' })], runStatus: 'failed' }).kind, 'error')
})

test('error: a known failure is named by its friendly title key', () => {
  assert.deepEqual(status({ entries: [user(), result({ is_error: true, text: NETWORK })], runStatus: 'failed' }), {
    kind: 'error', turn: 1, titleKey: 'streamLog.failure.network',
  })
  // Codex: the error code wins over its English reason.
  const codex = result({ is_error: true, text: 'Usage limit reached. You have hit your usage limit.', error_code: 'usageLimitExceeded' })
  assert.deepEqual(status({ entries: [user(), codex], runStatus: 'failed' }), { kind: 'error', turn: 1, titleKey: 'streamLog.failure.usage_limit' })
})

test('error: a stray SDK error line is named, never shown raw', () => {
  const stray = (text) => status({ entries: [user(), { kind: 'error', text }], runStatus: 'failed' })
  assert.deepEqual(stray(`Error: Claude Code returned an error result: ${NETWORK}${frames}`), {
    kind: 'error', turn: 1, titleKey: 'streamLog.failure.network',
  })
  assert.deepEqual(stray(`Error: Claude Code process terminated by signal SIGKILL${frames}`), {
    kind: 'error', turn: 1, titleKey: 'streamLog.failure.process_crashed',
  })
  assert.deepEqual(stray(`Error: Claude Code returned an error result: ${EDE}${frames}`), { kind: 'cancelled', turn: 1 })
  // The sidecar's own form: the message without `Error: ` and without frames.
  assert.deepEqual(stray(`Claude Code returned an error result: ${NETWORK}`), { kind: 'error', turn: 1, titleKey: 'streamLog.failure.network' })
})

test('background: the turn ended, only background tasks keep the run live (BG-03)', () => {
  const task = (description, extra = {}) => ({ taskId: description, taskType: 'local_bash', description, subagentType: null, ...extra })
  const entries = [user(), tool('Bash', { command: 'grep -n x $f' }, { result: ok }), result({ duration_ms: 4200, total_tokens: 900 })]
  const background = { turnDone: true, tasks: [task('grep -n x'), task('', { subagentType: 'Explore' })] }
  assert.deepEqual(status({ entries, running: true, background }), {
    kind: 'background', turn: 1, durationMs: 4200, tokens: 900, tasks: ['grep -n x', 'Explore'],
  })
  // Not over yet (a wake-up turn, a follow-up), or no task left: the old statuses.
  assert.equal(status({ entries: [...entries, user()], running: true, background: { ...background, turnDone: false } }).kind, 'thinking')
  assert.equal(status({ entries, running: true, background: { turnDone: true, tasks: [] } }).kind, 'thinking')
  // The snapshot came before the turn's result reached the log.
  assert.equal(status({ entries: entries.slice(0, 2), running: true, background }).kind, 'thinking')
  // A prompt waiting for an answer still comes first.
  const pending = { toolName: 'Bash', toolInput: { command: 'ls' } }
  assert.equal(status({ entries, running: true, background, pending }).kind, 'permission')
  // The run ended: the snapshot no longer counts.
  assert.equal(status({ entries, runStatus: 'done', background }).kind, 'done')
})

test('cancelled: the user stopped it, or the app closed / quota stopped it', () => {
  assert.deepEqual(status({ entries: [user(), user()], runStatus: 'cancelled' }), { kind: 'cancelled', turn: 2 })
  assert.equal(status({ entries: [user()], runStatus: 'done', endReason: 'app_closed' }).kind, 'cancelled')
  assert.equal(status({ entries: [user()], runStatus: 'done', endReason: 'quota' }).kind, 'cancelled')
})

test('turnSteps: only the last turn, with state and duration', () => {
  const entries = [
    user(),
    tool('Read', { file_path: 'old.ts' }, { result: ok }),
    user(),
    tool('Read', { file_path: 'a.ts' }, { result: ok, startedAt: 1000, endedAt: 1450 }),
    tool('Edit', { file_path: 'a.ts' }, { result: fail, elapsedSecs: 3 }),
    tool('Bash', { command: 'pnpm test' }, { startedAt: 5000 }),
    tool('mcp__x__y', {}, { result: ok }),
  ]
  const steps = turnSteps(entries)
  assert.deepEqual(steps.map((s) => [s.kind, s.detail, s.state, s.durationMs, s.startedAt]), [
    ['read', 'a.ts', 'done', 450, null],
    ['edit', 'a.ts', 'error', 3000, null],
    ['bash', 'pnpm test', 'running', null, 5000],
    ['other', '', 'done', null, null],
  ])
  assert.deepEqual(turnSteps([]), [])
})

test('turnTodos: the last TodoWrite of the last turn, none when it wrote none', () => {
  const write = (todos) => tool('TodoWrite', { todos })
  const entries = [
    user(),
    write([{ content: 'old', status: 'completed' }]),
    user(),
    write([{ content: 'a', status: 'completed' }, { content: 'b', status: 'pending' }]),
    write([{ content: 'a', status: 'completed' }, { content: 'b', status: 'in_progress' }, { content: ' ', status: 'pending' }]),
  ]
  const todos = turnTodos(entries)
  assert.deepEqual(todos.map((t) => t.status), ['completed', 'in_progress'])
  assert.deepEqual(todoProgress(todos), { done: 1, total: 2 })
  assert.deepEqual(turnTodos([user(), tool('Read')]), [])
})

test('turnTodos: the task list built over every turn, when the last turn touched it', () => {
  const created = (subject, id) => tool('TaskCreate', { subject }, { result: { content: `Task #${id} created successfully: ${subject}`, is_error: false } })
  const updated = (taskId, status) => tool('TaskUpdate', { taskId, status }, { result: ok })
  const entries = [user(), created('a', '1'), created('b', '2'), user(), updated('1', 'completed')]
  const todos = turnTodos(entries)
  assert.deepEqual(todos, [{ content: 'a', status: 'completed' }, { content: 'b', status: 'pending' }])
  assert.deepEqual(todoProgress(todos), { done: 1, total: 2 })
  // A later turn with no checklist activity: nothing for the bar.
  assert.deepEqual(turnTodos([...entries, user(), tool('Read')]), [])
  // A TodoWrite after the task calls in the same turn wins, and the other way round.
  const write = tool('TodoWrite', { todos: [{ content: 'w', status: 'pending' }] })
  assert.deepEqual(turnTodos([...entries, write]), [{ content: 'w', status: 'pending' }])
  assert.deepEqual(turnTodos([user(), write, created('c', '3')]), [{ content: 'c', status: 'pending' }])
})

test('stepKind and toolDetail', () => {
  assert.equal(stepKind('MultiEdit'), 'edit')
  assert.equal(stepKind('Glob'), 'search')
  assert.equal(stepKind('mcp__a__b'), 'other')
  assert.equal(toolDetail({ file_path: '/x/y.ts', command: 'c' }), 'c')
  assert.equal(toolDetail({ pattern: 'a'.repeat(300) }, 20).length, 20)
  assert.equal(toolDetail(null), '')
})

test('step marks stamp the tool entries; unknown ids and bad marks do nothing', () => {
  const state = createStreamState()
  applyStreamEvent(state, { type: 'assistant', message: { content: [{ type: 'tool_use', id: 't1', name: 'Bash', input: {} }] } })
  applyStreamEvent(state, { type: '_puppeteer_step_at', phase: 'start', ids: ['t1', 'nope'], at: 1000 })
  applyStreamEvent(state, { type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 't1', content: 'ok' }] } })
  applyStreamEvent(state, { type: '_puppeteer_step_at', phase: 'end', ids: ['t1'], at: 2500 })
  applyStreamEvent(state, { type: '_puppeteer_step_at', phase: 'sideways', ids: ['t1'], at: 9 })
  applyStreamEvent(state, { type: '_puppeteer_step_at', phase: 'end', ids: 'x', at: 9 })
  assert.equal(state.entries.length, 1)
  const [e] = state.entries
  assert.equal(e.startedAt, 1000)
  assert.equal(e.endedAt, 2500)
  assert.equal(e.result.content, 'ok')
  assert.equal(turnSteps([user(), e])[0].durationMs, 1500)
  applyStepMark(state, { phase: 'end', ids: ['t1'], at: 2500 })
  assert.equal(state.entries[0], e)
})

test('a saved log with step marks parses to the same entries as one without', () => {
  const lines = [
    { type: 'user', message: { role: 'user', content: 'run it' } },
    { type: 'assistant', message: { content: [{ type: 'tool_use', id: 't1', name: 'Bash', input: { command: 'ls' } }] } },
    { type: '_puppeteer_step_at', phase: 'start', ids: ['t1'], at: 10 },
    { type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 't1', content: 'a' }] } },
    { type: '_puppeteer_step_at', phase: 'end', ids: ['t1'], at: 90 },
  ]
  const withMarks = parseStreamLog(lines.map((l) => JSON.stringify(l)).join('\n')).entries
  const without = parseStreamLog(lines.filter((l) => l.type !== '_puppeteer_step_at').map((l) => JSON.stringify(l)).join('\n')).entries
  assert.equal(withMarks.length, without.length)
  assert.equal(withMarks[1].endedAt - withMarks[1].startedAt, 80)
  assert.equal(without[1].startedAt, undefined)
  assert.equal(turnSteps(without)[0].durationMs, null)
})
