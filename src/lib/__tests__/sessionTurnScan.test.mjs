// Unit tests for lib/sessionTurnScan.ts (the whole-session prompt list of the navigator and minimap).
// Run: node --test src/lib/__tests__/sessionTurnScan.test.mjs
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
const { scanSessionTurns } = await import('../sessionTurnScan.ts')

const rec = (offset, event) => ({ offset, json: JSON.stringify(event) })
const prompt = (text, at) => ({ type: 'user', message: { role: 'user', content: text }, ...(at === undefined ? {} : { at }) })
const toolResult = (id) => ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content: 'ok' }] } })
const upper = (t) => t.toUpperCase()

test('scanSessionTurns: one turn per prompt, with its offset and send time', () => {
  const turns = scanSessionTurns([
    rec(0, prompt('first', 1_700_000_000_000)),
    rec(120, toolResult('t1')),
    rec(300, prompt('second')),
  ], upper)
  assert.deepEqual(turns, [
    { label: 'FIRST', offset: 0, at: 1_700_000_000_000 },
    { label: 'SECOND', offset: 300 },
  ])
})

test('scanSessionTurns: an unparseable record is skipped, the rest still scan', () => {
  const turns = scanSessionTurns([
    { offset: 0, json: '{not json' },
    rec(40, prompt('only', 1_700_000_060_000)),
  ], upper)
  assert.deepEqual(turns, [{ label: 'ONLY', offset: 40, at: 1_700_000_060_000 }])
})
