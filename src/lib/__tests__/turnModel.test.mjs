// Unit tests for lib/turnModel.ts (where engine turns start and end) and the
// two views built on it: lib/turnActivity (fold blocks) and lib/turnActions
// (rows of buttons). Run: node --test src/lib/__tests__/turnModel.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { turnActivity } from '../turnActivity.ts'
import { turnAnswerText, turnFooters, turnPromptAt } from '../turnActions.ts'

const user = (text, extra = {}) => ({ kind: 'user', text, ...extra })
const text = (t, extra = {}) => ({ kind: 'text', text: t, ...extra })
const tool = (name, extra = {}) => ({ kind: 'tool', id: name, name, input: {}, result: { content: 'ok', is_error: false }, ...extra })
const result = (extra = {}) => ({ kind: 'result', text: '', is_error: false, ...extra })
const sub = { sub: true }

const answerRows = (entries, running = false) =>
  [...turnFooters(entries, running)].filter(([, f]) => f.side === 'answer')

test('T1: the answer stays visible when a background subagent works after the result', () => {
  const entries = [user('q'), tool('Agent'), text('ANSWER'), result(), tool('Read', sub)]
  const map = turnActivity(entries, false)
  assert.equal(map.memberOf.has(2), false, 'the answer is not folded')
  assert.equal(map.memberOf.has(4), true, 'the subagent call folds')
})

test('T2: a result closes the engine turn; each engine turn shows its answer and gets its own row', () => {
  const entries = [user('q'), tool('Bash'), text('A1'), result(), tool('Bash'), text('A2'), result()]
  const map = turnActivity(entries, false)
  assert.equal(map.memberOf.has(2), false, 'A1 is not folded')
  assert.equal(map.memberOf.has(5), false, 'A2 is not folded')
  assert.deepEqual(map.blocks.map((b) => b.members), [[1], [4]])
  assert.deepEqual(answerRows(entries).map(([at, f]) => [at, f.from, f.to]), [[3, 1, 3], [6, 4, 6]])
})

test('T4: subagent steps fold into the block but are not counted', () => {
  const entries = [user('q'), tool('Agent'), tool('Read', sub), tool('Grep', sub), text('A'), result()]
  const map = turnActivity(entries, false)
  assert.equal(map.blocks.length, 1)
  assert.equal(map.blocks[0].steps, 1)
  assert.deepEqual(map.blocks[0].members, [1, 2, 3])
})

test('T4b: a subagent edit folds (no diff card in the main thread) and still counts as a file edited', () => {
  const edit = tool('Edit', { ...sub, input: { file_path: '/a.ts' } })
  const entries = [user('q'), tool('Agent'), edit, text('A'), result()]
  const map = turnActivity(entries, false)
  assert.deepEqual(map.blocks[0].members, [1, 2])
  assert.equal(map.blocks[0].filesEdited, 1)
})

test('T5: Copy of the answer leaves out the subagent prose', () => {
  const entries = [user('q'), tool('Agent'), text('SUB SAYS', sub), text('A'), result()]
  const [[, f]] = answerRows(entries)
  const copied = turnAnswerText(entries, f.from, f.to)
  assert.equal(copied.includes('SUB SAYS'), false)
  assert.equal(copied, 'A')
})

test('an engine turn with only subagent work after a result gets a block but no answer row', () => {
  const entries = [user('q'), text('A'), result(), tool('Read', sub), text('sub note', sub)]
  const map = turnActivity(entries, false)
  assert.deepEqual(map.blocks.map((b) => [b.members, b.steps, b.keyAt]), [[[3, 4], 0, 2]])
  assert.deepEqual(answerRows(entries).map(([at]) => at), [2])
})

test('R5: rows of later engine turns point back to the user prompt; only the last one rewinds', () => {
  const entries = [
    user('q1', { turn: 1 }), text('A1'), result(), // engine turn 1
    tool('Bash'), text('A2'), result(), // engine turn 2, e.g. after a nudge
    user('q2', { turn: 2 }), text('B'), result(),
  ]
  const rows = [...turnFooters(entries, false)].map(([at, f]) => [at, f.side, turnPromptAt(f), f.rewindTurn])
  assert.deepEqual(rows, [
    [0, 'question', 0, 1],
    [2, 'answer', 0, null],
    [5, 'answer', 0, 2],
    [6, 'question', 6, 2],
    [8, 'answer', 6, null],
  ])
  // Fold blocks after a result are keyed by that result (stable when history is prepended).
  assert.deepEqual(turnActivity(entries, false).blocks.map((b) => b.keyAt), [2])
})

test('R5: a row-less engine turn (a resume marker) before the next prompt keeps the answer\'s rewind', () => {
  const entries = [user('q1', { turn: 1 }), text('A1'), result(), { kind: 'error', text: '--- resumed session ---' }, user('q2', { turn: 2 })]
  const rows = [...turnFooters(entries, false)].map(([at, f]) => [at, f.side, f.rewindTurn])
  assert.deepEqual(rows, [[0, 'question', 1], [2, 'answer', 2], [4, 'question', 2]])
})

test('R6: a log without result entries groups by user prompts only, as before', () => {
  const entries = [user('q'), tool('Read'), text('looking'), tool('Bash'), text('answer'), user('q2'), tool('Grep'), text('B')]
  const map = turnActivity(entries, false)
  assert.deepEqual(map.blocks.map((b) => [b.at, b.keyAt, b.members, b.steps]), [[1, 0, [1, 2, 3], 2], [6, 5, [6], 1]])
  assert.deepEqual(answerRows(entries).map(([at, f]) => [at, f.from, f.to]), [[4, 1, 4], [7, 6, 7]])
})

test('R6: while running, the open engine turn has no rows and runs; finished ones keep theirs', () => {
  const entries = [user('q'), tool('Bash'), text('A1'), result({ duration_ms: 900 }), tool('Read'), text('partial')]
  const rows = [...turnFooters(entries, true)].map(([at, f]) => [at, f.side])
  assert.deepEqual(rows, [[3, 'answer']], 'the question row hides while its turn runs, as before')
  assert.deepEqual(turnActivity(entries, true).blocks.map((b) => [b.members, b.running, b.durationMs]), [
    [[1], false, 900],
    [[4], true, null],
  ])
})

test('R6: a running log that ends on a result has nothing open: every row shows', () => {
  const entries = [user('q'), tool('Bash'), text('A'), result()]
  assert.deepEqual([...turnFooters(entries, true)].map(([at, f]) => [at, f.side]), [[0, 'question'], [3, 'answer']])
  assert.equal(turnActivity(entries, true).blocks[0].running, false)
})

test('engineTurns: split at prompts and results; empty ones left out; window head kept', async () => {
  const { engineTurns } = await import('../turnModel.ts')
  const entries = [
    text('tail'), result(), // 0-1: head of the window, closed
    user('q'), tool('Bash'), result(), // 2-4
    user('q2'), // 5: no engine turn yet before the next prompt
    user('q3'), tool('Read', sub), text('A'), // 6-8: open, running
  ]
  const shape = (running) =>
    engineTurns(entries, running).map((t) => [t.promptAt, t.openAt, t.from, t.to, t.resultAt, t.lastStep, t.hasSub, t.running])
  assert.deepEqual(shape(true), [
    [-1, -1, 0, 1, 1, -1, false, false],
    [2, 2, 3, 4, 4, 3, false, false],
    [6, 6, 7, 8, null, -1, true, true],
  ])
  assert.equal(shape(false)[2][7], false)
  assert.deepEqual(engineTurns([], true), [])
})

test('Codex phase: commentary after the last step folds; a final answer before a later step stays out', async () => {
  const { isAnswerText } = await import('../turnModel.ts')
  const entries = [
    user('q'),
    text('Listing the files.', { phase: 'commentary' }), // 1
    tool('Bash'), // 2
    text('Here is what I found.', { phase: 'final_answer' }), // 3
    tool('Read'), // 4: a step after the final answer
    text('One more thing to check.', { phase: 'commentary' }), // 5: after the last step
    result(),
  ]
  const members = turnActivity(entries, false).blocks[0].members
  assert.deepEqual(members, [1, 2, 4, 5], 'commentary folds wherever it is; the final answer never does')
  assert.equal(isAnswerText(entries[5], 5, { lastStep: 4 }), false)
  assert.equal(isAnswerText(entries[3], 3, { lastStep: 4 }), true)
})

test('Codex phase: without one (Claude, older Codex logs) the position decides, as before', async () => {
  const { isAnswerText } = await import('../turnModel.ts')
  const entries = [user('q'), text('looking'), tool('Bash'), text('ANSWER'), result()]
  assert.deepEqual(turnActivity(entries, false).blocks[0].members, [1, 2])
  assert.equal(isAnswerText(entries[3], 3, { lastStep: 2 }), true)
  assert.equal(isAnswerText(entries[1], 1, { lastStep: 2 }), false)
  assert.equal(isAnswerText(text('x', { phase: 'something_new' }), 1, { lastStep: 2 }), false, 'an unknown phase falls back to the position')
})
