// Unit tests for lib/hooksOffNotice.ts (the hooks-off notice, full or partial:
// once per session log, never in the side chat, a fixed chip in the session bar).
// Run: node --test src/lib/__tests__/hooksOffNotice.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// The lib imports siblings without an extension (Vite style); resolve those to
// `.ts` so Node's type stripping can load the module graph.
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
const { hasHooksOff, hooksNoticeKind, hooksOffKind, hooksOffRepeats, hooksOffSeenRun, isHooksOffLog, withHooksOffRepeats } =
  await import('../hooksOffNotice.ts')
const { parseStreamLog } = await import('../streamEvents.ts')
// The sidecar's own text: the app must know the notice the sidecar sends.
const { HOOKS_OFF_TEXT, HOOKS_PARTIAL_TEXT } = await import('../../../sidecar/run-settings.mjs')

const warn = { kind: 'log', level: 'warn', text: HOOKS_OFF_TEXT }
const partial = { kind: 'log', level: 'warn', text: HOOKS_PARTIAL_TEXT }
const user = (text) => ({ kind: 'user', text })
const reply = (text) => ({ kind: 'text', text })
// A saved log starts with its init record (parseStreamLog wants a JSON head).
const init = (model) => JSON.stringify({ type: 'system', subtype: 'init', model, session_id: 's-1' })
const codex = parseStreamLog([
  init('gpt-5'),
  '[log:info] [codex] codex-cli 0.80.0 at /x/codex',
  '[log:warn] [codex] codex-cli 0.1.0 is older than 0.50.0',
].join('\n')).entries

test('the notice is known by its words, as an entry or as a forwarded raw line', () => {
  assert.equal(isHooksOffLog(warn), true)
  assert.equal(isHooksOffLog({ kind: 'log', level: 'info', text: `[log:warn] ${HOOKS_OFF_TEXT}` }), true)
  assert.equal(isHooksOffLog({ kind: 'log', level: 'warn', text: 'something else' }), false)
  assert.equal(isHooksOffLog(reply(HOOKS_OFF_TEXT)), false)
  for (const e of codex) assert.equal(isHooksOffLog(e), false)
})

test('an old saved log line (no dedicated code) parses to the notice', () => {
  const { entries } = parseStreamLog(`${init('claude-opus-4-7')}\n[log:warn] ${HOOKS_OFF_TEXT}\n`)
  assert.deepEqual(entries.filter(isHooksOffLog).map((e) => [e.kind, e.level]), [['log', 'warn']])
})

test('of three notices among other rows only the first stays shown', () => {
  const entries = [warn, user('a'), reply('b'), { ...warn }, user('c'), { ...warn }, reply('d')]
  assert.deepEqual([...hooksOffRepeats(entries)], [3, 5])
  assert.equal(hooksOffRepeats(entries).has(0), false)
  const zen = new Set([2])
  assert.deepEqual([...withHooksOffRepeats(zen, entries)].sort(), [2, 3, 5])
  assert.deepEqual([...zen], [2]) // the Zen set itself is left as is
})

test('no repeat keeps the very same hidden set (no memo churn)', () => {
  const zen = new Set([1])
  assert.equal(withHooksOffRepeats(zen, [user('a'), reply('b')]), zen)
  assert.equal(withHooksOffRepeats(zen, [warn, user('a')]), zen)
  assert.equal(hooksOffRepeats([warn]).size, 0)
})

test('hasHooksOff: a Claude log with the notice yes, a Codex log no', () => {
  assert.equal(hasHooksOff([user('a'), warn]), true)
  assert.equal(hasHooksOff([user('a'), reply('b')]), false)
  assert.equal(hasHooksOff(codex), false)
  assert.equal(hasHooksOff([]), false)
})

test('the chip stays on for the run once seen, and resets on another run', () => {
  assert.equal(hooksOffSeenRun(null, 'r1', [warn]), 'r1')
  // A later window without the notice (paged out): still on for r1.
  assert.equal(hooksOffSeenRun('r1', 'r1', [user('a')]), 'r1')
  assert.equal(hooksOffSeenRun('r1', 'r2', [user('a')]), null)
  assert.equal(hooksOffSeenRun('r1', 'r2', [warn]), 'r2')
  assert.equal(hooksOffSeenRun('r1', null, [warn]), null)
  assert.equal(hooksOffSeenRun(null, 'r3', codex), null)
})

test('the partial notice has opening words of its own', () => {
  const opening = (text) => text.slice(0, text.indexOf(':'))
  assert.ok(!HOOKS_PARTIAL_TEXT.startsWith(opening(HOOKS_OFF_TEXT)))
  assert.ok(!HOOKS_OFF_TEXT.startsWith(opening(HOOKS_PARTIAL_TEXT)))
})

test('a notice reads as full or partial, also as a forwarded raw line', () => {
  assert.equal(hooksNoticeKind(warn), 'full')
  assert.equal(hooksNoticeKind({ kind: 'log', level: 'info', text: `[log:warn] ${HOOKS_OFF_TEXT}` }), 'full')
  assert.equal(hooksNoticeKind(partial), 'partial')
  assert.equal(hooksNoticeKind({ kind: 'log', level: 'info', text: `[log:warn] ${HOOKS_PARTIAL_TEXT}` }), 'partial')
  assert.equal(hooksNoticeKind(reply(HOOKS_PARTIAL_TEXT)), null)
  assert.equal(hooksNoticeKind({ kind: 'log', level: 'warn', text: 'something else' }), null)
  for (const e of codex) assert.equal(hooksNoticeKind(e), null)
})

test('partial notices are hidden after the first and kept out of the side chat', () => {
  const entries = [partial, user('a'), { ...partial }, reply('b'), { ...partial }]
  assert.deepEqual([...hooksOffRepeats(entries)], [2, 4])
  assert.deepEqual([...withHooksOffRepeats(new Set([1]), entries)].sort(), [1, 2, 4])
  assert.equal(isHooksOffLog(partial), true) // what lib/sideChat.ts filters on
  assert.equal(hasHooksOff([user('a'), partial]), true)
})

test('the chip names the kind of the last notice; a Codex log has none', () => {
  assert.equal(hooksOffKind([warn, user('a')]), 'full')
  assert.equal(hooksOffKind([warn, user('a'), partial]), 'partial')
  assert.equal(hooksOffKind([partial, warn]), 'full')
  assert.equal(hooksOffKind([user('a')]), null)
  assert.equal(hooksOffKind(codex), null)
})
