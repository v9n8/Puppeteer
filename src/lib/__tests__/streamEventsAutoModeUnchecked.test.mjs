// FU-58: a Claude turn that ended well but whose `result` carries only
// auto-mode skips ([auto_mode_unchecked]) is not shown as failed: the result
// entry is not an error and keeps the CLI texts for a muted note, so every
// reader that skips failed turns treats it as a success. Any other error, an
// `error_*` subtype and Codex results stay failed as before.
// Run: node --test src/lib/__tests__/streamEventsAutoModeUnchecked.test.mjs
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
const { failureRows } = await import('../turnFailureRows.ts')
const { fallbackLastTurnCut } = await import('../turnCut.ts')
const { turnAnswerText } = await import('../turnActions.ts')
const { conversationTurns } = await import('../conversationDigest.ts')
const { shownSuggestion } = await import('../promptSuggestion.ts')

const parse = (events) => parseStreamLogWindow(events.map((e) => JSON.stringify(e))).entries
const lastResult = (entries) => entries.filter((e) => e.kind === 'result').at(-1)
const prompt = (text) => ({ type: 'user', message: { role: 'user', content: text } })
const answer = (text) => ({ type: 'assistant', message: { id: 'm1', role: 'assistant', content: [{ type: 'text', text }] } })

// A real run: the turn completed, the CLI still set `is_error`.
const SKIP =
  'Auto mode could not check some actions Claude tried, so they did not run: Bash (2 calls). To run them, try again or use another permission mode. [auto_mode_unchecked]'
const autoOnly = (result, errors = [SKIP]) => ({
  type: 'result', subtype: 'success', is_error: true, terminal_reason: 'completed', stop_reason: 'end_turn',
  result, errors, duration_ms: 900, num_turns: 3,
})
const turn = [prompt('Check the labels.'), answer('Waiting for the agents.'), autoOnly('Waiting for the agents.')]

test('an auto-mode-only result is not an error: no failure card', () => {
  const r = lastResult(parse(turn))
  assert.equal(r.is_error, false)
  // The result repeats the last message: no "Completed" box either.
  assert.equal(r.text, '')
})

test('it keeps the CLI texts word for word for the muted note', () => {
  assert.deepEqual(lastResult(parse(turn)).auto_mode_unchecked, [SKIP])
  const second = 'Auto mode could not check some actions Claude tried, so they did not run: Bash. To run them, try again or use another permission mode. [auto_mode_unchecked]'
  const r = lastResult(parse([prompt('Q'), autoOnly('', [SKIP, second])]))
  assert.deepEqual(r.auto_mode_unchecked, [SKIP, second])
  // An empty result text never falls back to the skips (they are in the note).
  assert.equal(r.text, '')
  assert.equal(r.is_error, false)
})

test('a skip next to another error stays a failure listing both reasons', () => {
  const r = lastResult(parse([prompt('Q'), autoOnly('', [SKIP, 'API Error: 500'])]))
  assert.equal(r.is_error, true)
  assert.equal(r.auto_mode_unchecked, undefined)
  assert.equal(r.text, `${SKIP}\nAPI Error: 500`)
})

test('an error subtype with only skips stays a failure', () => {
  const r = lastResult(parse([prompt('Q'), { ...autoOnly(''), subtype: 'error_during_execution' }]))
  assert.equal(r.is_error, true)
  assert.equal(r.auto_mode_unchecked, undefined)
  assert.equal(r.text, SKIP)
})

test('readers that skip failed turns treat it as a success', () => {
  // Turn-failure rows: a cut mark is not linked to the result.
  const cut = { type: '_puppeteer_turn_cut', reason: 'user', at: '2026-12-28T07:10:00.000Z' }
  const withCut = parse([...turn, cut])
  const at = withCut.findIndex((e) => e.kind === 'result')
  assert.equal(failureRows(withCut).cutOf.has(at), false)
  // Turn cut of an old cancelled log: the result does not suppress it.
  assert.deepEqual(fallbackLastTurnCut(parse(turn), { status: 'cancelled', end_reason: null }), { reason: '', at: '' })
  // A result with its own text: part of the copied answer and of the digest.
  const own = parse([prompt('Q'), autoOnly('Done.')])
  assert.equal(turnAnswerText(own, 0, own.length - 1), 'Done.')
  assert.deepEqual(conversationTurns(own), [{ question: 'Q', answer: 'Done.' }])
  // The suggested next prompt is offered.
  const suggestion = { type: 'prompt_suggestion', suggestion: 'Next step?', uuid: 'u1', session_id: 's1' }
  assert.equal(shownSuggestion(parse([...turn, suggestion])), 'Next step?')
})

test('Codex failures are unchanged (sidecar-codex endTurn shapes)', () => {
  const failed = lastResult(parse([prompt('Q'), { type: 'result', subtype: 'error_during_execution', is_error: true, num_turns: 1, errors: ['stream disconnected'] }]))
  assert.equal(failed.is_error, true)
  assert.equal(failed.text, 'stream disconnected')
  assert.equal(failed.auto_mode_unchecked, undefined)
  const maxTurns = lastResult(parse([prompt('Q'), { type: 'result', subtype: 'error_max_turns', is_error: true, num_turns: 40 }]))
  assert.equal(maxTurns.is_error, true)
  assert.equal(maxTurns.text, '')
  assert.equal(maxTurns.auto_mode_unchecked, undefined)
  // Even a marker-like reason under an error subtype stays a failure.
  const marked = lastResult(parse([prompt('Q'), { type: 'result', subtype: 'error_during_execution', is_error: true, num_turns: 1, errors: [SKIP] }]))
  assert.equal(marked.is_error, true)
  assert.equal(marked.auto_mode_unchecked, undefined)
})
