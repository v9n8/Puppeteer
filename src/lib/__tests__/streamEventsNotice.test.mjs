// Unit tests for engine notices (`system` / `informational`) in lib/streamEvents.ts:
// a user hook's block reason or feedback, shown as one plain-text line.
// Run: node --test src/lib/__tests__/streamEventsNotice.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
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
const { applyStreamEvent, createStreamState, parseStreamLog } = await import('../streamEvents.ts')

const notice = (extra = {}) => ({ type: 'system', subtype: 'informational', ...extra })
function run(events) {
  const state = createStreamState()
  for (const e of events) applyStreamEvent(state, e)
  return state
}

test('an informational line with content becomes one notice entry', () => {
  const { entries } = run([notice({ content: 'blocked: x', level: 'warning' })])
  assert.deepEqual(entries, [{ kind: 'notice', level: 'warning', text: 'blocked: x' }])
})

test('an informational line without text adds nothing', () => {
  const { entries } = run([notice({ content: '' }), notice({ content: '   ' }), notice(), notice({ content: 42 })])
  assert.deepEqual(entries, [])
})

test('a saved run log replays the notice; a missing level reads as info', () => {
  const log = [
    JSON.stringify(notice({ content: 'blocked: x', level: 'notice' })),
    JSON.stringify(notice({ content: 'no level' })),
  ].join('\n')
  assert.deepEqual(parseStreamLog(log).entries, [
    { kind: 'notice', level: 'notice', text: 'blocked: x' },
    { kind: 'notice', level: 'info', text: 'no level' },
  ])
})

test('a repeated line for one tool_use_id replaces the earlier one; another id adds a line', () => {
  const { entries } = run([
    notice({ content: 'step 1', tool_use_id: 'tu1' }),
    notice({ content: 'step 2', tool_use_id: 'tu1' }),
    notice({ content: 'other', tool_use_id: 'tu2' }),
  ])
  assert.deepEqual(entries, [
    { kind: 'notice', level: 'info', text: 'step 2', toolUseId: 'tu1' },
    { kind: 'notice', level: 'info', text: 'other', toolUseId: 'tu2' },
  ])
})

test('a notice inside engine turns does not stop a late steer from moving', () => {
  const prompt = (t, extra = {}) => ({ type: 'user', message: { role: 'user', content: [{ type: 'text', text: t }] }, ...extra })
  const say = (t) => ({ type: 'assistant', message: { content: [{ type: 'text', text: t }] }, parent_tool_use_id: null })
  const think = { type: 'assistant', message: { content: [{ type: 'thinking', thinking: '' }] }, parent_tool_use_id: null }
  const result = (t) => ({ type: 'result', subtype: 'success', result: t, is_error: false })
  const { entries } = run([
    prompt('q'), think, prompt('STEER', { steer: true }), notice({ content: 'hook said a' }), say('OLD'), result('OLD'),
    notice({ content: 'hook said b' }), say('NEW'), result('NEW'),
  ])
  const shape = entries.map((e) => (e.kind === 'user' ? `user:${e.text}` : e.kind === 'text' ? `text:${e.text}` : e.kind))
  assert.deepEqual(shape, ['user:q', 'thinking', 'notice', 'text:OLD', 'result', 'user:STEER', 'notice', 'text:NEW', 'result'])
})

test('StreamLog renders notices through EngineNoticeLine, as plain text', () => {
  const log = readFileSync(new URL('../../components/StreamLog.vue', import.meta.url), 'utf8')
  assert.match(log, /<EngineNoticeLine v-else-if="entry\.kind === 'notice'" :level="entry\.level" :text="entry\.text" \/>/)
  const line = readFileSync(new URL('../../components/sessions/EngineNoticeLine.vue', import.meta.url), 'utf8')
  assert.doesNotMatch(line, /v-html/)
  assert.match(line, /\{\{ t\('streamLog\.engineNotice', \{ text \}\) \}\}/)
})
