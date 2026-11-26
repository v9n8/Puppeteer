// Unit tests for the session marks the app writes to a run's stderr
// (`--- resumed session … ---` and kin): a muted log line, not an error, and
// never the entry a row of buttons hangs under.
// Run: node --test src/lib/__tests__/streamEventsMarks.test.mjs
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
const { parseStreamLogWindow, stderrEntry } = await import('../streamEvents.ts')
const { turnFooters } = await import('../turnActions.ts')
const { turnActivity } = await import('../turnActivity.ts')
const { turnStatus } = await import('../turnStatus.ts')

const RESUMED = '--- resumed session s1 at 2026-11-15T01:30:29+00:00 ---'
const line = (o) => JSON.stringify(o)
const userLine = (text) => line({ type: 'user', message: { role: 'user', content: text } })
const textLine = (text) => line({ type: 'assistant', message: { content: [{ type: 'text', text }] } })
const toolLine = (id) => line({ type: 'assistant', message: { content: [{ type: 'tool_use', id, name: 'Read', input: {} }] } })
const resultLine = (text) => line({ type: 'result', result: text, is_error: false })

test('a resume mark in a log is a muted info log, not an error', () => {
  const { entries } = parseStreamLogWindow([`[stderr] ${RESUMED}`])
  assert.deepEqual(entries, [{ kind: 'log', level: 'info', text: RESUMED, mark: true }])
})

test('fork and rewind marks are muted info marks too', () => {
  for (const text of [
    '--- forked session s1 into a new session at t ---',
    "--- rewound to before the session's first turn; started a new session at t ---",
  ]) {
    assert.deepEqual(parseStreamLogWindow([`[stderr] ${text}`]).entries, [{ kind: 'log', level: 'info', text, mark: true }])
  }
})

test('marks saying context was lost or the run stopped stay at warning level', () => {
  for (const text of [
    '--- session stopped to switch the Claude account (background tasks included); the next message resumes on it ---',
    '--- the forked conversation cannot be continued; started a new session at t (earlier context is not available to the agent) ---',
    '--- transcript for session s1 no longer exists; started a new session at t (earlier context is not available to the agent) ---',
  ]) {
    assert.deepEqual(parseStreamLogWindow([`[stderr] ${text}`]).entries, [{ kind: 'log', level: 'warn', text, mark: true }])
    assert.deepEqual(stderrEntry(text), { kind: 'log', level: 'warn', text, mark: true })
  }
})

test('a warning mark after a turn without a result does not make the turn an error', () => {
  const stop = '--- session stopped to switch the Claude account (background tasks included); the next message resumes on it ---'
  const { entries } = parseStreamLogWindow([userLine('one'), textLine('Answer one.'), `[stderr] ${stop}`])
  assert.equal(turnStatus({ entries, running: false }).kind, 'done')
  assert.equal(turnFooters(entries, false).get(1)?.side, 'answer')
})

test('any other stderr line stays an error', () => {
  for (const text of ['boom', 'Error: Claude Code returned an error result', '--- not closed', '---']) {
    assert.deepEqual(parseStreamLogWindow([`[stderr] ${text}`]).entries, [{ kind: 'error', text }])
  }
})

test('the live stores get the same entry from stderrEntry', () => {
  assert.deepEqual(stderrEntry(RESUMED), { kind: 'log', level: 'info', text: RESUMED, mark: true })
  assert.deepEqual(stderrEntry('boom'), { kind: 'error', text: 'boom' })
})

test('the answer row stays under the answer when a mark follows its result', () => {
  const { entries } = parseStreamLogWindow([
    userLine('one'),
    textLine('Answer one.'),
    resultLine('Answer one.'),
    `[stderr] ${RESUMED}`,
    userLine('two'),
  ])
  const markAt = entries.findIndex((e) => e.mark)
  const footers = turnFooters(entries, false)
  assert.equal(footers.has(markAt), false)
  const answer = [...footers.entries()].find(([, f]) => f.side === 'answer')
  assert.ok(answer[0] < markAt)
})

test('the answer row stays under the answer in a log without results', () => {
  const { entries } = parseStreamLogWindow([
    userLine('one'),
    toolLine('t1'),
    textLine('Answer one.'),
    `[stderr] ${RESUMED}`,
    userLine('two'),
  ])
  const textAt = entries.findIndex((e) => e.kind === 'text')
  const markAt = entries.findIndex((e) => e.mark)
  const footers = turnFooters(entries, false)
  assert.equal(footers.get(textAt)?.side, 'answer')
  assert.equal(footers.get(textAt)?.to, textAt)
  assert.equal(footers.has(markAt), false)
  assert.equal(turnActivity(entries, false).memberOf.has(markAt), false)
})

test('a mark after a turn without a result does not make the turn an error', () => {
  const { entries } = parseStreamLogWindow([userLine('one'), textLine('Answer one.'), `[stderr] ${RESUMED}`])
  assert.equal(turnStatus({ entries, running: false }).kind, 'done')
})
