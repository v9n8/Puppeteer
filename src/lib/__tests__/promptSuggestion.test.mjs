// UX-104: the SDK's `prompt_suggestion` (sent after a turn's `result`) rides on
// that result entry, and one chip offers it under the last turn while nothing
// came after it. Run: node --test src/lib/__tests__/promptSuggestion.test.mjs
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
const { parseStreamLogWindow } = await import('../streamEvents.ts')
const { shownSuggestion } = await import('../promptSuggestion.ts')
const { turnActivity } = await import('../turnActivity.ts')
const { turnFooters } = await import('../turnActions.ts')
const { entriesToPlainText } = await import('../entriesPlainText.ts')

const parse = (events) => parseStreamLogWindow(events.map((e) => (typeof e === 'string' ? e : JSON.stringify(e)))).entries
const prompt = (text) => ({ type: 'user', message: { role: 'user', content: text } })
const answer = (text, id = 'm1') => ({ type: 'assistant', message: { id, role: 'assistant', content: [{ type: 'text', text }] } })
const ok = { type: 'result', subtype: 'success', is_error: false, result: '', duration_ms: 900, num_turns: 1 }
const failed = { type: 'result', subtype: 'error_during_execution', is_error: true, result: '', errors: ['stopped'] }
const suggestion = (text) => ({ type: 'prompt_suggestion', suggestion: text, uuid: 'u1', session_id: 's1' })
const turn = [prompt('Name a prime between 10 and 20.'), answer('11 is one.'), ok]

test('a suggestion after the result rides on that result, no entry of its own', () => {
  const without = parse(turn)
  const entries = parse([...turn, suggestion('And one between 20 and 30?')])
  assert.equal(entries.length, without.length)
  assert.equal(entries.at(-1).kind, 'result')
  assert.equal(entries.at(-1).suggestion, 'And one between 20 and 30?')
  assert.equal(shownSuggestion(entries), 'And one between 20 and 30?')
})

test('the log written between the result and the suggestion does not move it', () => {
  const entries = parse([...turn, '[log:info] Turn finished', { type: 'turn_timing', engine: 'claude' }, suggestion('Next?')])
  assert.equal(entries.filter((e) => e.kind === 'result').at(-1).suggestion, 'Next?')
  assert.equal(shownSuggestion(entries), 'Next?')
})

test('no result yet, a blank or a non-text suggestion: nothing', () => {
  assert.equal(shownSuggestion(parse([prompt('hi'), suggestion('Next?')])), null)
  assert.equal(parse([prompt('hi'), suggestion('Next?')]).length, 1)
  assert.equal(shownSuggestion(parse([...turn, suggestion('   ')])), null)
  assert.equal(shownSuggestion(parse([...turn, { type: 'prompt_suggestion', suggestion: 42 }])), null)
  assert.equal(shownSuggestion(parse(turn)), null)
})

test('the chip goes once the user wrote again, even before an answer', () => {
  const entries = parse([...turn, suggestion('Next?'), prompt('Something else')])
  assert.equal(shownSuggestion(entries), null)
  // Only the latest turn offers one: an earlier turn's suggestion stays put.
  const later = parse([...turn, suggestion('Next?'), prompt('Something else'), answer('Sure.', 'm2'), ok])
  assert.equal(shownSuggestion(later), null)
})

test('no chip under a failed or cut turn, nor while a turn the engine woke up runs', () => {
  assert.equal(shownSuggestion(parse([prompt('go'), answer('half'), failed, suggestion('Retry?')])), null)
  const cut = parse([...turn, suggestion('Next?'), { type: '_puppeteer_turn_cut', reason: 'user' }])
  assert.equal(cut.at(-1).kind, 'turn_cut')
  assert.equal(shownSuggestion(cut), null)
  assert.equal(shownSuggestion(parse([...turn, suggestion('Next?'), answer('A task finished.', 'm3')])), null)
})

test('turn stats, footers and plain text read the same with a suggestion', () => {
  const without = parse(turn)
  const entries = parse([...turn, suggestion('And one between 20 and 30?')])
  assert.deepEqual(turnActivity(entries, false), turnActivity(without, false))
  assert.deepEqual([...turnFooters(entries, false)], [...turnFooters(without, false)])
  assert.equal(entriesToPlainText(entries), entriesToPlainText(without))
})
