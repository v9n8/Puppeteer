// Codex async questions (`request_user_input_async`): the sidecar's
// `async_question` line becomes a text entry with `question` (never the turn's
// answer), the card's reply quotes the question so a reopened log tells an
// answer from another message, and the card wiring in StreamLog / the composer.
// Run: node --test src/lib/__tests__/asyncQuestion.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'
import { readFileSync } from 'node:fs'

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
const { answerMessage, answerOf, answerRoute, asyncQuestionOf, canSubmit, questionCardState } = await import('../asyncQuestion.ts')
const { applyStreamEvent, createStreamState, parseStreamLog } = await import('../streamEvents.ts')
const { turnActivity } = await import('../turnActivity.ts')

const title = 'Which part of PR #1880 should I continue?'
const options = ['Review PR #1880', 'Summarise the open comments', 'Continue the implementation']
const text = `${title}\n- ${options.join('\n- ')}`
// The line sidecar-codex/async-question.mjs writes (see test-async-question.mjs).
const asked = (questions = [{ title, options }], extra = {}) => ({
  type: 'assistant',
  message: { id: 'codex-q', role: 'assistant', content: [{ type: 'text', text }], async_question: { questions } },
  ...extra,
})
const say = (t, phase) => ({ type: 'assistant', message: { id: `codex-${t}`, role: 'assistant', content: [{ type: 'text', text: t }], ...(phase ? { phase } : {}) } })
const prompt = (t, extra = {}) => ({ type: 'user', message: { role: 'user', content: t }, ...extra })
const use = (id, name, input) => ({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id, name, input }] } })
const res = (id) => ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content: 'ok', is_error: false }] } })
const one = { questions: [{ title, options }] }
const two = { questions: [{ title: 'Target?', options: ['main', 'dev'] }, { title: 'Run\nthe tests?', options: ['yes', 'no'] }] }

const entriesOf = (events) => {
  const state = createStreamState()
  for (const e of events) applyStreamEvent(state, e)
  return state.entries
}

test('the sidecar line becomes a text entry with its question, no phase; a sub-agent\'s stays plain', () => {
  const [e] = entriesOf([asked()])
  assert.equal(e.kind, 'text')
  assert.equal(e.text, text)
  assert.deepEqual(e.question, one)
  assert.equal(e.phase, undefined)
  const [sub] = entriesOf([asked(undefined, { parent_tool_use_id: 'agent-1' })])
  assert.equal(sub.question, undefined)
})

test('asyncQuestionOf: every question needs a title and an option, labels trimmed in order', () => {
  assert.deepEqual(asyncQuestionOf({ questions: [{ title: ' T ', options: [' a ', '', 3, 'b'] }] }), { questions: [{ title: 'T', options: ['a', 'b'] }] })
  for (const bad of [null, 'x', {}, { questions: [] }, { questions: 'x' }, { questions: [{ title: 'T', options: null }] }, { questions: [{ title: '', options: ['a'] }] }]) {
    assert.equal(asyncQuestionOf(bad), null, JSON.stringify(bad))
  }
  const [e] = entriesOf([asked([{ title: 'Free?', options: null }])])
  assert.equal(e.question, undefined, 'unreadable: plain text')
})

test('an old log (plain text tagged final_answer) still renders as text', () => {
  const old = JSON.stringify({ type: 'assistant', message: { id: 'codex-old', role: 'assistant', content: [{ type: 'text', text }], phase: 'final_answer' } })
  const entries = parseStreamLog([JSON.stringify(prompt('continue the PR')), old].join('\n')).entries
  const e = entries.find((x) => x.kind === 'text')
  assert.equal(e.text, text)
  assert.equal(e.phase, 'final_answer')
  assert.equal(e.question, undefined)
})

test('one question: an option or typed text goes under a quote of the question', () => {
  assert.equal(answerMessage(one, [options[1]]), `> ${title}\n\n${options[1]}`)
  assert.equal(answerOf(one, answerMessage(one, [options[1]])), options[1])
  const typed = '  Do both,\nreview first  '
  assert.equal(answerOf(one, answerMessage(one, [typed])), typed.trim())
  assert.equal(canSubmit(one, ['   ']), false)
  assert.equal(canSubmit(one, []), false)
  assert.equal(canSubmit(one, ['x']), true)
  assert.equal(answerOf(one, 'Review it please'), null)
  const multi = { questions: [{ title: 'Line one\nline two', options: ['a'] }] }
  assert.equal(answerMessage(multi, ['a']), '> Line one\n> line two\n\na')
})

test('several questions: one message, answers numbered in question order; submit waits for all', () => {
  assert.equal(canSubmit(two, ['dev']), false)
  assert.equal(canSubmit(two, ['dev', ' ']), false)
  assert.equal(canSubmit(two, ['dev', 'yes']), true)
  const msg = answerMessage(two, ['dev', 'yes'])
  assert.equal(msg, '> 1. Target?\n> 2. Run the tests?\n\n1. dev\n2. yes')
  assert.equal(answerOf(two, msg), '1. dev\n2. yes')
  assert.equal(answerOf(one, msg), null, 'another question\'s answer is not this one\'s')
})

test('card state: the first user message after the question decides', () => {
  const base = entriesOf([prompt('continue the PR'), asked()])
  const at = base.findIndex((e) => e.question)
  assert.deepEqual(questionCardState(base, at, true), { state: 'open' })
  assert.deepEqual(questionCardState(base, at, false), { state: 'expired' }, 'the session can take no message')
  const answered = [...base, { kind: 'text', text: 'Working on it.' }, { kind: 'user', text: answerMessage(one, [options[0]]), steer: true }, { kind: 'user', text: 'later' }]
  assert.deepEqual(questionCardState(answered, at, true), { state: 'answered', answer: options[0] })
  assert.deepEqual(questionCardState([...base, { kind: 'user', text: 'never mind', steer: true }], at, true), { state: 'expired' })
  assert.deepEqual(questionCardState([...base, { kind: 'user', text: 'other' }, { kind: 'user', text: answerMessage(one, ['x']) }], at, true), { state: 'expired' })
})

test('card state from a reopened log: answered with its answer, or expired', () => {
  const log = (reply) => parseStreamLog([prompt('continue the PR'), asked(), say('Reading.', 'commentary'), prompt(reply, { steer: true })].map((e) => JSON.stringify(e)).join('\n')).entries
  const answered = log(answerMessage(one, [options[2]]))
  assert.deepEqual(questionCardState(answered, answered.findIndex((e) => e.question), false), { state: 'answered', answer: options[2] })
  const expired = log('Something else entirely')
  assert.deepEqual(questionCardState(expired, expired.findIndex((e) => e.question), true), { state: 'expired' })
})

test('answerRoute: steer only into a busy turn with Steer on', () => {
  assert.equal(answerRoute(true, true), 'steer')
  assert.equal(answerRoute(false, true), 'message')
  assert.equal(answerRoute(true, false), 'message')
  assert.equal(answerRoute(false, false), 'message')
})

test('turnActivity: the question never folds and is not the answer; the final answer stays in view', () => {
  const events = [
    prompt('continue the PR'), say('Reading the PR.', 'commentary'), use('c1', 'Bash', { command: 'gh pr view' }), res('c1'),
    asked(), use('c2', 'Bash', { command: 'git log' }), res('c2'), say('Reviewed it.', 'final_answer'),
  ]
  const entries = entriesOf(events)
  const q = entries.findIndex((e) => e.question)
  const answer = entries.findIndex((e) => e.phase === 'final_answer')
  for (const running of [false, true]) {
    const map = turnActivity(entries, running)
    assert.equal(map.memberOf.has(q), false, `running=${running}`)
    for (const b of map.blocks) assert.equal(b.narration.includes(q), false)
    if (!running) assert.equal(map.memberOf.has(answer), false)
  }
  assert.equal(entries[q].phase, undefined)
})

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')

test('wiring: StreamLog wraps the text branch in the card; the card falls back to the text', () => {
  const log = read('../../components/StreamLog.vue')
  assert.match(log, /<AsyncQuestionCard v-else-if="entry\.kind === 'text'" :entries="entries" :at="i" :run-id="runId">/)
  const card = read('../../components/sessions/AsyncQuestionCard.vue')
  assert.match(card, /useRunSessionOptional\(\)/)
  assert.match(card, /<slot \/>/)
  assert.match(card, /v-for="[^"]*" [^>]*\n?[^<]*/)
  assert.match(card, /<button/)
  assert.match(card, /<(textarea|input|Textarea|Input)\b/)
  for (const key of ['title', 'other', 'send', 'answered', 'expired']) assert.match(card, new RegExp(`streamLog\\.asyncQuestion\\.${key}`), key)
  for (const name of ['questionCardState', 'answerMessage', 'canSubmit', 'answerQuestion']) assert.match(card, new RegExp(name), name)
  // A picked option is shown by colour only, so screen readers need aria-pressed;
  // option labels may repeat, so list keys come from the index.
  assert.match(card, /:aria-pressed="several \? isPicked\(k, label\) : undefined"/)
  assert.doesNotMatch(card, /:key="label"/)
})

test('wiring: the composer sends a card\'s answer by the steer rule', () => {
  const composer = read('../../components/sessions/useRunComposer.ts')
  assert.match(composer, /useQuestionAnswer\(/)
  assert.match(composer, /answerQuestion/)
  const sender = read('../../components/sessions/useQuestionAnswer.ts')
  assert.match(sender, /answerRoute\(turnBusy\.value, features\.isOn\('sessions\.steer'\)\) === 'steer'/)
  assert.match(sender, /sendMessage\(/)
})
