// Unit tests for lib/turnActions.ts (the row of buttons under each chat turn).
// Run: node --test src/lib/__tests__/turnActions.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { TURN_ACTION_FEATURES, answerAnchorAt, footerMemoKey, turnActionText, turnActions, turnAnswerText, turnFooters, turnPromptAt } from '../turnActions.ts'

const user = (text) => ({ kind: 'user', text })
const text = (t) => ({ kind: 'text', text: t })
const tool = () => ({ kind: 'tool', id: 't', name: 'Bash', input: {} })
const result = (t, is_error = false) => ({ kind: 'result', text: t, is_error })

const rows = (entries, running = false) =>
  [...turnFooters(entries, running)].map(([at, f]) => [at, f.side, f.from, f.to, f.hasText])

test('turnFooters: question row under the prompt, answer row under the turn’s last entry', () => {
  const entries = [{ kind: 'system' }, user('q1'), text('a1'), result(''), user('q2'), text('a2')]
  assert.deepEqual(rows(entries), [
    [1, 'question', 1, 1, true],
    [3, 'answer', 2, 3, true],
    [4, 'question', 4, 4, true],
    [5, 'answer', 5, 5, true],
  ])
})

test('turnFooters: tool calls between answer texts stay in one turn, row after the last entry', () => {
  const entries = [user('q'), text('looking'), tool(), { kind: 'thinking', text: 'hm' }, tool(), text('done')]
  assert.deepEqual(rows(entries), [
    [0, 'question', 0, 0, true],
    [5, 'answer', 1, 5, true],
  ])
})

test('turnFooters: compact / injected / command entries do not start a new turn', () => {
  const entries = [
    user('q'),
    text('a'),
    { kind: 'compact', summary: 's' },
    { kind: 'injected', source: 'skill', text: 'body' },
    { kind: 'command', name: '/compact' },
    text('b'),
  ]
  assert.deepEqual(rows(entries), [
    [0, 'question', 0, 0, true],
    [5, 'answer', 1, 5, true],
  ])
})

test('turnFooters: a prompt with no answer yet has only its question row', () => {
  assert.deepEqual(rows([user('q1'), text('a1'), user('q2')]), [
    [0, 'question', 0, 0, true],
    [1, 'answer', 1, 1, true],
    [2, 'question', 2, 2, true],
  ])
})

test('turnFooters: an answer of tool calls only gets a row without text', () => {
  assert.deepEqual(rows([user('q'), tool(), result('')]), [
    [0, 'question', 0, 0, true],
    [2, 'answer', 1, 2, false],
  ])
})

test('turnFooters: an answer of errors / logs only gets no row', () => {
  const entries = [user('q'), { kind: 'error', text: 'boom' }, result('rate limited', true)]
  assert.deepEqual(rows(entries), [[0, 'question', 0, 0, true]])
})

test('turnFooters: while running, the open turn has no answer row; its question and earlier turns keep theirs', () => {
  const entries = [user('q1'), text('a1'), user('q2'), text('partial')]
  assert.deepEqual(rows(entries, true), [
    [0, 'question', 0, 0, true],
    [1, 'answer', 1, 1, true],
    [2, 'question', 2, 2, true],
  ])
})

test('turnFooters: while running, an image-only prompt keeps a row without text', () => {
  const entries = [{ kind: 'user', text: '', images: [{}], at: 4 }, text('partial')]
  const f = turnFooters(entries, true)
  assert.deepEqual([...f.keys()], [0])
  assert.deepEqual(f.get(0), turnFooters(entries, false).get(0))
  assert.equal(f.get(0).hasText, false)
  assert.equal(f.get(0).sentAt, 4)
})

test('turnFooters: while running, a background wake-up keeps its question row', () => {
  const entries = [{ kind: 'user', text: 'q', at: 1 }, text('a'), result(''), { kind: 'injected', source: 'task', text: 'done' }, text('partial')]
  const f = turnFooters(entries, true)
  assert.deepEqual([...f.keys()], [0, 2])
  assert.deepEqual(f.get(0), turnFooters(entries, false).get(0))
  assert.equal(f.get(2).side, 'answer')
})

test('turnFooters: the tail of a turn whose prompt is outside the window still gets its answer row', () => {
  const entries = [text('rest of an earlier answer'), tool(), user('q'), text('a')]
  assert.deepEqual(rows(entries), [
    [1, 'answer', 0, 1, true],
    [2, 'question', 2, 2, true],
    [3, 'answer', 3, 3, true],
  ])
})

test('turnFooters: a system banner alone before the first prompt gets no row', () => {
  assert.deepEqual(rows([{ kind: 'system' }, user('q'), text('a')]), [
    [1, 'question', 1, 1, true],
    [2, 'answer', 2, 2, true],
  ])
})

test('turnFooters: an image-only prompt has a question row without text', () => {
  assert.deepEqual(rows([{ kind: 'user', text: '', images: [{}] }]), [[0, 'question', 0, 0, false]])
})

test('turnFooters: empty log has no rows', () => {
  assert.equal(turnFooters([], false).size, 0)
  assert.equal(turnFooters([], true).size, 0)
})

test('turnAnswerText: joins the answer texts as markdown, skipping tool calls and thinking', () => {
  const entries = [
    user('q'),
    text('Plan:\n\n| a | b |\n|---|---|\n| 1 | 2 |'),
    tool(),
    { kind: 'thinking', text: 'secret thoughts' },
    text('```ts\nconst x = 1\n```\n'),
  ]
  assert.equal(
    turnAnswerText(entries, 1, 4),
    'Plan:\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```ts\nconst x = 1\n```',
  )
})

test('turnAnswerText: keeps a result’s own text, drops a failed result and blank entries', () => {
  const entries = [text('a'), text('   '), result('final words'), result('boom', true), result('')]
  assert.equal(turnAnswerText(entries, 0, 4), 'a\n\nfinal words')
})

test('turnAnswerText: stays inside the range', () => {
  const entries = [text('before'), text('inside'), text('after')]
  assert.equal(turnAnswerText(entries, 1, 1), 'inside')
  assert.equal(turnAnswerText(entries, 2, 9), 'after')
})

test('turnAnswerText: leaves out the entries folded into the turn\'s block', () => {
  const entries = [text('Reading.'), tool(), text('Now the tests.'), tool(), text('All green.'), result('')]
  assert.equal(turnAnswerText(entries, 0, 5, new Map([[0, 0], [1, 0], [2, 0], [3, 0]])), 'All green.')
  assert.equal(turnAnswerText(entries, 0, 5, new Set()), 'Reading.\n\nNow the tests.\n\nAll green.', 'nothing folded')
})

test('turnActionText: the prompt for a question; for an answer what shows outside the block, the whole turn for its view', () => {
  const entries = [user('q'), text('Reading.'), tool(), text('All green.'), result('')]
  const [[qAt, q], [, a]] = [...turnFooters(entries, false)]
  const folded = new Set([1, 2])
  assert.equal(qAt, 0)
  for (const action of ['copy', 'quote', 'fullscreen', 'fullscreenTurn', 'saveNote']) {
    assert.equal(turnActionText(entries, q, action, folded), 'q', `question ${action}`)
  }
  for (const action of ['copy', 'quote', 'fullscreen', 'saveNote']) {
    assert.equal(turnActionText(entries, a, action, folded), 'All green.', `answer ${action}`)
  }
  assert.equal(
    turnActionText(entries, a, 'fullscreenTurn', folded),
    'Reading.\n\nAll green.',
    'the whole-turn view shows the narration too: its Copy MD source keeps it',
  )
})

test('answerAnchorAt: the first answer text with a message id that is not folded', () => {
  const entries = [
    { kind: 'text', text: 'Reading.', mid: 'm1' }, // folded
    { kind: 'text', text: 'sub', mid: 'm2', sub: true },
    { kind: 'text', text: '  ', mid: 'm3' },
    { kind: 'text', text: 'no id' },
    { kind: 'text', text: 'Answer.', mid: 'm4' },
  ]
  assert.equal(answerAnchorAt(entries, 0, 4, new Set([0])), 4)
  assert.equal(answerAnchorAt(entries, 0, 4), 0, 'nothing folded')
  assert.equal(answerAnchorAt(entries, 1, 3), -1, 'none in range')
})

const allOn = () => true
const allOff = () => false
const ctx = { hasText: true, hasQuoteTarget: true, canSaveNote: true }

test('turnActions: question offers Copy and Fullscreen, nothing behind ⋯', () => {
  assert.deepEqual(turnActions('question', allOn, ctx), { primary: ['copy', 'fullscreen'], overflow: [] })
})

test('turnActions: a running question offers Copy, Fullscreen and Bookmark, nothing behind ⋯', () => {
  const running = { ...ctx, canRewind: false, canEditResend: false, canFork: false, bookmarked: false }
  assert.deepEqual(turnActions('question', allOn, running), { primary: ['copy', 'fullscreen', 'bookmark'], overflow: [] })
  // An image-only prompt has nothing to copy or enlarge.
  assert.deepEqual(turnActions('question', allOn, { ...running, hasText: false }), { primary: ['bookmark'], overflow: [] })
})

test('turnActions: a question without text has no buttons', () => {
  assert.deepEqual(turnActions('question', allOn, { ...ctx, hasText: false }), { primary: [], overflow: [] })
})

test('turnActions: answer with everything on', () => {
  assert.deepEqual(turnActions('answer', allOn, ctx), {
    primary: ['copy', 'quote', 'fullscreen', 'fullscreenTurn'],
    overflow: ['saveNote'],
  })
})

test('turnActions: quote follows text_tools.selection.quote, notes follow productivity.notes', () => {
  const only = (id) => (f) => f === id
  assert.deepEqual(turnActions('answer', only(TURN_ACTION_FEATURES.saveNote), ctx), {
    primary: ['copy', 'fullscreen', 'fullscreenTurn'],
    overflow: ['saveNote'],
  })
  assert.deepEqual(turnActions('answer', only(TURN_ACTION_FEATURES.quote), ctx), {
    primary: ['copy', 'quote', 'fullscreen', 'fullscreenTurn'],
    overflow: [],
  })
  assert.equal(TURN_ACTION_FEATURES.quote, 'text_tools.selection.quote')
  assert.equal(TURN_ACTION_FEATURES.saveNote, 'productivity.notes')
})

test('turnActions: every gated feature off leaves the ungated buttons and no ⋯', () => {
  assert.deepEqual(turnActions('answer', allOff, ctx), {
    primary: ['copy', 'fullscreen', 'fullscreenTurn'],
    overflow: [],
  })
})

test('turnActions: no quote target hides Quote; a surface without capture hides the note', () => {
  assert.deepEqual(turnActions('answer', allOn, { ...ctx, hasQuoteTarget: false, canSaveNote: false }), {
    primary: ['copy', 'fullscreen', 'fullscreenTurn'],
    overflow: [],
  })
})

test('turnActions: an answer of tool calls only offers just Fullscreen turn', () => {
  assert.deepEqual(turnActions('answer', allOn, { ...ctx, hasText: false }), {
    primary: ['fullscreenTurn'],
    overflow: [],
  })
})

test("turnActions: the side chat's answer adds Quote to main session right after Quote", () => {
  const side = { ...ctx, hasQuoteMainTarget: true }
  assert.deepEqual(turnActions('answer', allOn, side), {
    primary: ['copy', 'quote', 'quoteMain', 'fullscreen', 'fullscreenTurn'],
    overflow: ['saveNote'],
  })
  assert.equal(TURN_ACTION_FEATURES.quoteMain, 'text_tools.selection.quote')
  // Quote's switch off hides both; no text, neither.
  const quoteOff = (f) => f !== 'text_tools.selection.quote'
  assert.deepEqual(turnActions('answer', quoteOff, side).primary, ['copy', 'fullscreen', 'fullscreenTurn'])
  assert.deepEqual(turnActions('answer', allOn, { ...side, hasText: false }).primary, ['fullscreenTurn'])
  // Never on a question row; a synced session leaves it clickable.
  assert.ok(!turnActions('question', allOn, side).primary.includes('quoteMain'))
  const synced = turnActions('answer', allOn, { ...side, mirrored: true })
  assert.ok(synced.primary.includes('quoteMain'))
  assert.ok(!(synced.disabled ?? []).includes('quoteMain'))
})

const rewindTurns = (entries, running = false) =>
  [...turnFooters(entries, running)].map(([at, f]) => [at, f.side, f.rewindTurn])

test('turnFooters: a question rewinds to its own snapshot, an answer to the next question’s', () => {
  const entries = [
    { kind: 'user', text: 'q1', turn: 1 },
    text('a1'),
    // A conductor nudge (its own snapshot turn) stays inside the turn.
    { kind: 'injected', source: 'session', text: 'worker done' },
    text('a1 again'),
    { kind: 'user', text: 'q2', turn: 3 },
    text('a2'),
  ]
  assert.deepEqual(rewindTurns(entries), [
    [0, 'question', 1],
    [3, 'answer', 3],
    [4, 'question', 3],
    // The last answer left the workspace as it is now: nothing to go back to.
    [5, 'answer', null],
  ])
})

test('turnFooters: prompts without a snapshot turn give no rewind target', () => {
  assert.deepEqual(rewindTurns([user('q1'), text('a1'), { kind: 'user', text: 'q2', turn: 4 }, text('a2')]), [
    [0, 'question', null],
    [1, 'answer', 4],
    [2, 'question', 4],
    [3, 'answer', null],
  ])
})

test('turnActions: Rewind sits last behind ⋯ on both sides, only when the surface can rewind', () => {
  const can = { ...ctx, canRewind: true }
  assert.deepEqual(turnActions('question', allOn, can), { primary: ['copy', 'fullscreen'], overflow: ['rewind'] })
  assert.deepEqual(turnActions('question', allOn, { ...can, hasText: false }), { primary: [], overflow: ['rewind'] })
  assert.deepEqual(turnActions('answer', allOn, can).overflow, ['saveNote', 'rewind'])
  assert.deepEqual(turnActions('answer', allOn, { ...can, hasText: false }).overflow, ['rewind'])
  assert.deepEqual(turnActions('answer', allOn, ctx).overflow, ['saveNote'])
  const rewindOff = (f) => f !== TURN_ACTION_FEATURES.rewind
  assert.deepEqual(turnActions('question', rewindOff, can).overflow, [])
  assert.equal(TURN_ACTION_FEATURES.rewind, 'sessions.rewind')
})

test('turnActions: Edit and resend sits inline on the question only, with Rewind on', () => {
  const can = { ...ctx, canEditResend: true, canRewind: true }
  assert.deepEqual(turnActions('question', allOn, can), { primary: ['copy', 'editResend', 'fullscreen'], overflow: ['resend', 'rewind'] })
  assert.deepEqual(turnActions('question', allOn, { ...can, hasText: false }).primary, ['editResend'])
  assert.deepEqual(turnActions('question', allOn, { ...can, bookmarked: false }).primary, ['copy', 'editResend', 'fullscreen', 'bookmark'])
  assert.ok(!turnActions('answer', allOn, can).primary.includes('editResend'))
  assert.ok(!turnActions('answer', allOn, can).overflow.includes('editResend'))
  const rewindOff = (f) => f !== TURN_ACTION_FEATURES.rewind
  assert.deepEqual(turnActions('question', rewindOff, can), { primary: ['copy', 'fullscreen'], overflow: [] })
  assert.equal(TURN_ACTION_FEATURES.editResend, 'sessions.rewind')
})

test('turnActions: on a synced session Edit and resend, Resend and Rewind show disabled; Fork stays', () => {
  const synced = { ...ctx, mirrored: true, canRewind: false, canEditResend: false, canFork: true, bookmarked: false }
  assert.deepEqual(turnActions('question', allOn, synced), {
    primary: ['copy', 'editResend', 'fullscreen', 'bookmark'],
    overflow: ['resend', 'rewind'],
    disabled: ['editResend', 'resend', 'rewind'],
  })
  assert.deepEqual(turnActions('answer', allOn, synced), {
    primary: ['copy', 'quote', 'bookmark', 'fullscreen', 'fullscreenTurn'],
    overflow: ['saveNote', 'fork', 'rewind'],
    disabled: ['rewind'],
  })
  // Each only while its feature is on.
  const rewindOff = (f) => f !== TURN_ACTION_FEATURES.rewind
  assert.deepEqual(turnActions('question', rewindOff, synced), { primary: ['copy', 'fullscreen', 'bookmark'], overflow: [] })
})

test('turnActions: a turn typed in the CLI (no turn to rewind to, not bookmarkable) still shows them disabled', () => {
  const cliRow = { ...ctx, mirrored: true }
  assert.deepEqual(turnActions('question', allOn, cliRow), {
    primary: ['copy', 'editResend', 'fullscreen'],
    overflow: ['resend', 'rewind'],
    disabled: ['editResend', 'resend', 'rewind'],
  })
  assert.deepEqual(turnActions('answer', allOn, { ...cliRow, hasText: false }).disabled, ['rewind'])
})

test('MsgActions marks every row of a synced session, not only rows with a turn to rewind to', () => {
  const src = readFileSync(new URL('../../components/sessions/MsgActions.vue', import.meta.url), 'utf8')
  const line = src.match(/^\s*mirrored: .*$/m)?.[0] ?? ''
  assert.match(line, /props\.state\.surface\?\.\(\)\?\.mirrored\?\.\(\)/)
  assert.doesNotMatch(line, /rewindTurn/)
})

test('turnActions: a session of the app gets no disabled list', () => {
  const can = { ...ctx, canEditResend: true, canRewind: true, mirrored: false }
  assert.deepEqual(turnActions('question', allOn, can), { primary: ['copy', 'editResend', 'fullscreen'], overflow: ['resend', 'rewind'] })
})

test('turnActions: Resend is behind ⋯ of the question, above Rewind, on the same conditions as the pencil', () => {
  const can = { ...ctx, canEditResend: true, canRewind: true }
  assert.deepEqual(turnActions('question', allOn, can).overflow, ['resend', 'rewind'])
  assert.deepEqual(turnActions('question', allOn, { ...can, canRewind: false }).overflow, ['resend'])
  assert.ok(!turnActions('question', allOn, { ...can, canEditResend: false }).overflow.includes('resend'))
  assert.ok(!turnActions('question', allOff, can).overflow.includes('resend'))
  assert.ok(!turnActions('answer', allOn, can).overflow.includes('resend'))
  assert.equal(TURN_ACTION_FEATURES.resend, 'sessions.rewind')
})

test('turnActions: Fork from here is behind ⋯ on the answer only, above Rewind', () => {
  const can = { ...ctx, canFork: true }
  assert.deepEqual(turnActions('answer', allOn, can).overflow, ['saveNote', 'fork'])
  assert.deepEqual(turnActions('answer', allOn, { ...can, hasText: false }).overflow, ['fork'])
  assert.deepEqual(turnActions('answer', allOn, { ...can, canRewind: true }).overflow, ['saveNote', 'fork', 'rewind'])
  // The fork keeps the whole turn: none on the question.
  assert.deepEqual(turnActions('question', allOn, can).overflow, [])
  assert.deepEqual(turnActions('answer', allOn, ctx).overflow, ['saveNote'])
})

test('turnActions: Bookmark sits inline on both sides, only where the surface can bookmark', () => {
  for (const bookmarked of [false, true]) {
    const can = { ...ctx, bookmarked }
    assert.deepEqual(turnActions('question', allOn, can).primary, ['copy', 'fullscreen', 'bookmark'])
    assert.deepEqual(turnActions('question', allOn, { ...can, hasText: false }).primary, ['bookmark'])
    assert.deepEqual(turnActions('answer', allOn, can).primary, ['copy', 'quote', 'bookmark', 'fullscreen', 'fullscreenTurn'])
    assert.deepEqual(turnActions('answer', allOn, { ...can, hasText: false }).primary, ['bookmark', 'fullscreenTurn'])
  }
  // No feature gates it; null / absent = the surface has no bookmarks.
  assert.deepEqual(turnActions('question', allOff, { ...ctx, bookmarked: false }).primary, ['copy', 'fullscreen', 'bookmark'])
  assert.ok(!turnActions('answer', allOn, { ...ctx, bookmarked: null }).primary.includes('bookmark'))
  assert.ok(!turnActions('answer', allOn, ctx).primary.includes('bookmark'))
})

test('turnPromptAt: a row’s turn starts at its question, or before the window for a tail', () => {
  const footers = turnFooters([text('tail'), user('q1'), text('a1')], false)
  assert.deepEqual([...footers].map(([at, f]) => [at, turnPromptAt(f)]), [
    [0, -1],
    [1, 1],
    [2, 1],
  ])
})

const times = (entries, running = false) =>
  [...turnFooters(entries, running)].map(([at, f]) => [at, f.side, f.sentAt, f.durationMs, f.endedAt])

test('turnFooters: the question carries its prompt time, the answer the result length and its end mark', () => {
  const entries = [
    { kind: 'user', text: 'q', at: 1000 },
    text('a'),
    { kind: 'result', text: '', is_error: false, duration_ms: 161_000, turnEndAt: 162_000 },
  ]
  assert.deepEqual(times(entries), [
    [0, 'question', 1000, undefined, undefined],
    [2, 'answer', undefined, 161_000, 162_000],
  ])
})

test('turnFooters: an old log has no times, only the result length', () => {
  const f = turnFooters([user('q'), text('a'), { kind: 'result', text: '', is_error: false, duration_ms: 5 }], false)
  assert.ok(!('sentAt' in f.get(0)))
  assert.deepEqual([f.get(2).durationMs, 'endedAt' in f.get(2)], [5, false])
  const none = turnFooters([user('q'), text('a')], false)
  assert.ok(!('durationMs' in none.get(1)) && !('endedAt' in none.get(1)))
})

test('turnFooters: a mirrored answer takes the length its end mark carries', () => {
  const entries = [{ kind: 'user', text: 'q', at: 1 }, text('a'), { kind: 'text', text: 'b', turnEndAt: 9, turnDurationMs: 8 }]
  assert.deepEqual(times(entries), [
    [0, 'question', 1, undefined, undefined],
    [2, 'answer', undefined, 8, 9],
  ])
})

test('turnFooters: two engine turns of one prompt each show their own length', () => {
  const entries = [
    user('q'),
    text('a1'),
    { kind: 'result', text: '', is_error: false, duration_ms: 100, turnEndAt: 1100 },
    text('a2'),
    { kind: 'result', text: '', is_error: false, duration_ms: 200, turnEndAt: 2200 },
  ]
  assert.deepEqual(times(entries), [
    [0, 'question', undefined, undefined, undefined],
    [2, 'answer', undefined, 100, 1100],
    [4, 'answer', undefined, 200, 2200],
  ])
})

test('footerMemoKey: changes when a time lands on the row', () => {
  const entries = [user('q'), text('a'), result('')]
  const before = footerMemoKey(turnFooters(entries, false).get(2))
  entries[2] = { ...entries[2], turnEndAt: 7 }
  assert.notEqual(footerMemoKey(turnFooters(entries, false).get(2)), before)
  const q = footerMemoKey(turnFooters(entries, false).get(0))
  entries[0] = { ...entries[0], at: 3 }
  assert.notEqual(footerMemoKey(turnFooters(entries, false).get(0)), q)
  assert.equal(footerMemoKey(undefined), '')
})

test('turnFooters: while running, the open turn’s question keeps its row and its time', () => {
  const entries = [{ kind: 'user', text: 'q1', at: 1 }, text('a1'), { kind: 'user', text: 'q2', at: 2 }, text('partial')]
  const f = turnFooters(entries, true)
  assert.deepEqual([...f.keys()], [0, 1, 2])
  assert.deepEqual(f.get(2), { side: 'question', from: 2, to: 2, promptAt: 2, hasText: true, rewindTurn: null, sentAt: 2 })
  assert.deepEqual(f.get(2), turnFooters(entries, false).get(2))
})

test('turnFooters: while running, a question without a time keeps its row', () => {
  const f = turnFooters([{ kind: 'user', text: 'q', at: 1 }, text('a'), result(''), user('q2'), text('partial')], true)
  assert.deepEqual([...f.keys()], [0, 2, 3])
  assert.equal(f.get(3).side, 'question')
  assert.ok(!('sentAt' in f.get(3)))
})

test('footerMemoKey: the running question’s row keeps its key when the turn ends', () => {
  // The row reads the run state itself, so its buttons come back without a new key.
  const entries = [{ kind: 'user', text: 'q', at: 5 }, text('partial')]
  const running = turnFooters(entries, true).get(0)
  const done = turnFooters(entries, false).get(0)
  assert.deepEqual(running, done)
  assert.equal(footerMemoKey(running), footerMemoKey(done))
})
