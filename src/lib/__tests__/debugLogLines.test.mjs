// Debug / trace diagnostics (`_puppeteer_log` levels the host writes as
// `[log:debug]` / `[log:trace]`) stay in the run log file but never become a
// chat row when a log is parsed: desktop reload and paging, subagent views and
// the Controller history all read logs through this one parser.
// Run: node --test src/lib/__tests__/debugLogLines.test.mjs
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
const { isDebugLogLevel, parseStreamLog, parseStreamLogWindow } = await import('../streamEvents.ts')

const init = JSON.stringify({ type: 'system', subtype: 'init', session_id: 's', model: 'm', cwd: '/w', tools: [] })
const logs = (entries) => entries.filter((e) => e.kind === 'log')

test('debug and trace are the hidden levels; every other level is shown', () => {
  assert.equal(isDebugLogLevel('debug'), true)
  assert.equal(isDebugLogLevel('trace'), true)
  for (const level of ['info', 'warn', 'error', 'notice']) assert.equal(isDebugLogLevel(level), false, level)
})

test('a parsed log window drops debug / trace lines and keeps the other levels', () => {
  const { entries } = parseStreamLogWindow([
    '[log:debug] usage capture skipped: Error: usage request timed out',
    '[log:info] Turn finished',
    '[log:trace] codex: span closed',
    '[log:warn] codex-cli 0.1.0 is older than 0.50.0',
    '[log:error] hook failed',
    '[log:notice] other level',
  ])
  assert.deepEqual(logs(entries), [
    { kind: 'log', level: 'info', text: 'Turn finished' },
    { kind: 'log', level: 'warn', text: 'codex-cli 0.1.0 is older than 0.50.0' },
    { kind: 'log', level: 'error', text: 'hook failed' },
    { kind: 'log', level: 'notice', text: 'other level' },
  ])
})

test('a whole saved log (reload) shows no row for a debug line between two records', () => {
  const state = parseStreamLog([init, '[log:debug] live output of task t1 not shown', '[log:info] kept'].join('\n'))
  assert.deepEqual(logs(state.entries), [{ kind: 'log', level: 'info', text: 'kept' }])
})
