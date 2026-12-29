// The `_puppeteer_plan_review_pending` log record (runs::plan_review_mark) is
// for the resume only: the history view must not show it as an entry.
// Run: node --test src/lib/__tests__/planReviewMark.test.mjs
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
const { parseStreamLog } = await import('../streamEvents.ts')

const turn = [
  { type: 'system', subtype: 'init', session_id: 's', cwd: '/w', model: 'gpt-5' },
  { type: 'user', message: { role: 'user', content: 'Plan the login fix' } },
  { type: 'assistant', message: { id: 'm1', role: 'assistant', content: [{ type: 'text', text: 'Here is the plan.' }] } },
  { type: 'result', subtype: 'success', result: 'Here is the plan.' },
]
const marker = { type: '_puppeteer_plan_review_pending', at: '2026-12-29T10:00:00Z' }
const log = (records) => records.map((r) => JSON.stringify(r)).join('\n') + '\n'

test('a plan review marker adds no entry to the history view', () => {
  const without = parseStreamLog(log(turn))
  const withMarker = parseStreamLog(log([...turn, marker]))
  assert.ok(without.entries.length > 0)
  assert.deepEqual(withMarker.entries, without.entries)
})
