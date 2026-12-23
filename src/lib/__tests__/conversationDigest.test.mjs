// Unit tests for lib/conversationDigest.ts (a log as questions + final answers).
// Run: node --test src/lib/__tests__/conversationDigest.test.mjs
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
const { DIGEST_LABELS_EN, conversationDigest, conversationTurns } = await import('../conversationDigest.ts')
const { parseStreamLogWindow } = await import('../streamEvents.ts')

const entriesOf = (records) => parseStreamLogWindow(records.map((r) => (typeof r === 'string' ? r : JSON.stringify(r)))).entries
const prompt = (text) => ({ type: 'user', message: { role: 'user', content: text } })
const say = (id, text, extra = {}) => ({
  type: 'assistant', message: { id, role: 'assistant', content: [{ type: 'text', text }], ...extra.message }, parent_tool_use_id: extra.parent ?? null,
})
const think = (text) => ({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'thinking', thinking: text }] }, parent_tool_use_id: null })
const use = (id, name, input, parent = null) => ({
  type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id, name, input }] }, parent_tool_use_id: parent,
})
const res = (id, content) => ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content, is_error: false }] } })
const done = (text) => ({ type: 'result', subtype: 'success', is_error: false, result: text })
const init = { type: 'system', subtype: 'init', session_id: 's', model: 'm', cwd: '/w', tools: ['Read'] }

test('Claude: only the prompt and the final text of each turn, not thinking, tools, sub-agent or stderr', () => {
  const entries = entriesOf([
    init,
    prompt('What does f do?'),
    think('Let me look'),
    say('m1', 'Reading the file.'),
    use('t1', 'Agent', { prompt: 'look' }),
    say('m2', 'Sub-agent notes', { parent: 't1' }),
    res('t1', 'sub done'),
    '[stderr] warning: slow disk',
    say('m3', 'It maps a list.'),
    done('It maps a list.'),
    prompt('And g?'),
    use('t2', 'Read', { file_path: '/w/g.ts' }), res('t2', 'code'),
    say('m4', 'g filters.'),
    done('g filters.'),
  ])
  assert.deepEqual(conversationTurns(entries), [
    { question: 'What does f do?', answer: 'It maps a list.' },
    { question: 'And g?', answer: 'g filters.' },
  ])
})

test('Codex: commentary and tools are left out, the final answer stays', () => {
  const codex = (id, text, phase) => ({ type: 'assistant', message: { id, role: 'assistant', content: [{ type: 'text', text }], phase } })
  const entries = entriesOf([
    prompt('List the files'),
    codex('c-0', 'Listing files.', 'commentary'),
    use('c1', 'Bash', { command: 'ls' }), res('c1', 'a.txt'),
    codex('c-1', 'One file: a.txt', 'final_answer'),
    codex('c-2', 'Checked twice.', 'commentary'),
    { type: 'result' },
  ])
  assert.deepEqual(conversationTurns(entries), [{ question: 'List the files', answer: 'One file: a.txt' }])
})

test('the running last turn is left out; a turn ended by a turn-end mark or a later turn stays', () => {
  const t = (text) => ({ kind: 'text', text })
  assert.deepEqual(conversationTurns([{ kind: 'user', text: 'a' }, t('A'), { kind: 'user', text: 'b' }, t('B')]),
    [{ question: 'a', answer: 'A' }])
  assert.deepEqual(conversationTurns([{ kind: 'user', text: 'a' }, { kind: 'text', text: 'A', turnEndAt: 5 }]),
    [{ question: 'a', answer: 'A' }])
  assert.deepEqual(conversationTurns([{ kind: 'user', text: 'a' }, t('A'), { kind: 'turn_cut', reason: 'stopped' }]),
    [{ question: 'a', answer: 'A' }])
  // Still streaming: no answer yet.
  assert.deepEqual(conversationTurns([{ kind: 'user', text: 'a' }, { kind: 'text', text: 'A', streaming: true }]), [])
})

test('a steer is folded into the question of its turn', () => {
  const entries = [
    { kind: 'user', text: 'Fix it' },
    { kind: 'tool', id: 't', name: 'Read', input: {} },
    { kind: 'user', text: ' also add a test ', steer: true },
    { kind: 'text', text: 'Fixed, with a test.' },
    { kind: 'result', text: '', is_error: false },
  ]
  assert.deepEqual(conversationTurns(entries), [{ question: 'Fix it\n\nalso add a test', answer: 'Fixed, with a test.' }])
})

test('a turn with no answer text (error only) is skipped; a clean result text is the last resort', () => {
  const entries = [
    { kind: 'user', text: 'a' },
    { kind: 'error', text: 'boom' },
    { kind: 'result', text: 'boom', is_error: true },
    { kind: 'user', text: 'b' },
    { kind: 'tool', id: 't', name: 'Read', input: {} },
    { kind: 'result', text: 'From the result', is_error: false },
  ]
  assert.deepEqual(conversationTurns(entries), [{ question: 'b', answer: 'From the result' }])
})

test('conversationDigest: blocks in order with the labels; none → empty', () => {
  const entries = [{ kind: 'user', text: 'q1' }, { kind: 'text', text: 'a1' }, { kind: 'user', text: 'q2' }, { kind: 'text', text: 'a2' }, { kind: 'result', text: '', is_error: false }]
  assert.deepEqual(conversationDigest(entries, 1000), {
    text: '**Question:** q1\n\n**Answer:** a1\n\n**Question:** q2\n\n**Answer:** a2', turns: 2, truncated: false,
  })
  assert.deepEqual(DIGEST_LABELS_EN, { question: 'Question', answer: 'Answer' })
  assert.equal(conversationDigest(entries, 1000, { question: 'Hỏi', answer: 'Đáp' }).text.split('\n\n')[0], '**Hỏi:** q1')
  assert.deepEqual(conversationDigest([], 1000), { text: '', turns: 0, truncated: false })
})

test('conversationDigest: over the limit keeps the beginning and never splits a surrogate pair', () => {
  const long = 'x'.repeat(50)
  const entries = [{ kind: 'user', text: 'q1' }, { kind: 'text', text: long }, { kind: 'user', text: 'q2' }, { kind: 'text', text: 'a2' }, { kind: 'result', text: '', is_error: false }]
  const d = conversationDigest(entries, 40)
  assert.equal(d.truncated, true)
  assert.equal(d.turns, 1)
  assert.ok(d.text.length <= 40)
  assert.ok(d.text.startsWith('**Question:** q1'))
  // '**Question:** q\n\n**Answer:** ' is 29 units; the emoji takes units 29-30: a cut at 30 drops its half.
  const emoji = [{ kind: 'user', text: 'q' }, { kind: 'text', text: '😀😀😀' }, { kind: 'result', text: '', is_error: false }]
  const e = conversationDigest(emoji, 30)
  assert.equal(e.truncated, true)
  assert.equal(e.text, '**Question:** q\n\n**Answer:**')
  assert.equal(conversationDigest(emoji, 31).text, '**Question:** q\n\n**Answer:** 😀')
  assert.equal(conversationDigest(emoji, -3).text, '')
})
