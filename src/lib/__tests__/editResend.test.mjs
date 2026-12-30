// Unit tests for lib/editResend.ts ("Edit and resend" a sent message, UX-30).
// Run: node --test src/lib/__tests__/editResend.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  REWIND_ERRORS, beginEdit, canEditResend, canRewind, editDraftOf, editResendRefusal, endEdit, rewindErrorKey,
  rewindErrorMessage, rewindStep,
} from '../editResend.ts'
import { composeWithQuotes, pendingRunQuotes, quoteSetViews } from '../quote.ts'
import { draftsDiffer as differ } from '../draftDiff.ts'

const run = (over = {}) => ({ status: 'done', engine: 'claude', ...over })
const idle = { running: false, sending: false }

test('canEditResend: a stopped Claude / Codex session that has run, where Rewind takes the conversation back', () => {
  for (const status of ['done', 'failed', 'cancelled']) {
    assert.equal(canEditResend(run({ status }), idle), true, status)
    assert.equal(canEditResend(run({ status, engine: 'codex' }), idle), true, `codex ${status}`)
  }
  assert.equal(canEditResend(run({ status: 'running' }), idle), false)
  assert.equal(canEditResend(run({ status: 'fetched' }), idle), false)
  assert.equal(canEditResend(run({ engine: 'shell' }), idle), false)
  assert.equal(canEditResend(null, idle), false)
})

test('canEditResend: hidden while running or sending, and for a Conductor worker', () => {
  assert.equal(canEditResend(run(), { running: true, sending: false }), false)
  assert.equal(canEditResend(run(), { running: false, sending: true }), false)
  assert.equal(canEditResend(run({ role: 'worker' }), idle), false)
  assert.equal(canEditResend(run({ conductor_run_id: 'c1' }), idle), false)
  assert.equal(canEditResend(run({ role: 'conductor', conductor_run_id: null }), idle), true)
})

const quoteRow = (over = {}) => ({
  id: 'q', run_id: 'r1', quote_set: 's', position: 0, kind: 'entry', source_run_id: 'r1', source_entry_id: 'msg_1',
  block_index: 0, start_offset: 4, end_offset: 7, path: null, line_start: null, line_end: null, excerpt: 'cat',
  note: '', created_at: 'c', source_offset: 120, ...over,
})

test('editDraftOf: the typed text, the quotes as cards again and the images; resending gives the same prompt', () => {
  let n = 0
  const rows = [
    quoteRow({ id: 'b', position: 1, kind: 'file', source_entry_id: null, path: 'src/a.ts', line_start: 3, line_end: 5, excerpt: 'let a = 1' }),
    quoteRow({ id: 'a', note: 'see' }),
  ]
  const text = composeWithQuotes([{ excerpt: 'cat', note: 'see' }, { excerpt: 'let a = 1', path: 'src/a.ts', lines: { start: 3, end: 5 } }], 'why?')
  const image = { media_type: 'image/png', data: 'AAA' }
  const draft = editDraftOf({ text, quotes: rows, images: [image] }, () => `id-${++n}`)
  assert.equal(draft.text, 'why?')
  assert.deepEqual(draft.quotes, [
    { id: 'id-1', kind: 'entry', excerpt: 'cat', note: 'see', run_id: 'r1', source_entry_id: 'msg_1', block_index: 0, start: 4, end: 7 },
    { id: 'id-2', kind: 'file', excerpt: 'let a = 1', path: 'src/a.ts', lines: { start: 3, end: 5 } },
  ])
  assert.deepEqual(draft.images, [image])
  assert.notEqual(draft.images[0], image)
  assert.equal(composeWithQuotes(draft.quotes, draft.text), text)
})

test('editDraftOf: a message without quotes or images is its text', () => {
  assert.deepEqual(editDraftOf({ text: 'fix the login', quotes: [] }, () => 'x'), { text: 'fix the login', quotes: [], images: [] })
})

test('editDraftOf: a quote whose source a Rewind cut still goes out with its excerpt; its card says it is gone', () => {
  const rows = [quoteRow({ source_offset: null })]
  const text = composeWithQuotes([{ excerpt: 'cat' }], 'again')
  const draft = editDraftOf({ text, quotes: rows }, () => 'q1')
  assert.equal(draft.quotes.length, 1)
  assert.equal(composeWithQuotes(draft.quotes, draft.text), text)
  // Resent: the source is no longer on screen, so the card is not pending.
  const sent = pendingRunQuotes('r1', 'set', draft.quotes).map((q) => ({ ...q, pending: false }))
  assert.equal(quoteSetViews(sent).get('set').cards[0].jumpable, false)
})

test('beginEdit / endEdit: the draft set aside comes back, nothing lost', () => {
  const draft = { text: 'half-written', images: [], files: [{ name: 'a', path: '/a' }] }
  const first = beginEdit(null, { runId: 'r1', turn: 3, number: 2 }, draft)
  assert.deepEqual(first, { runId: 'r1', turn: 3, number: 2, stash: draft, rewound: false })
  // Editing another message of the same session: the composer holds the first
  // edit by then, the draft set aside is still the original one.
  const second = beginEdit(first, { runId: 'r1', turn: 5, number: 4 }, { text: 'the first edit', images: [], files: [] })
  assert.equal(second.turn, 5)
  // The store still holds the draft set aside (an equal copy): that one comes back.
  assert.equal(endEdit(second, { ...draft }, differ), draft)
  // Another session: its own draft.
  const other = { text: 'other', images: [], files: [] }
  assert.equal(endEdit(beginEdit(second, { runId: 'r2', turn: 1, number: null }, other), { ...other }, differ), other)
})

test('endEdit: the stored draft when it differs from the one set aside', () => {
  const draft = { text: 'half-written', images: [], files: [] }
  const edit = beginEdit(null, { runId: 'r1', turn: 3, number: 2 }, draft)
  // Another window stored a newer draft during the edit.
  const stored = { text: 'half-written', images: [], files: [], quotes: [{ id: 'q1', kind: 'text', excerpt: 'cat' }] }
  assert.equal(endEdit(edit, stored, differ), stored)
})

test('rewindStep: refuse when the conversation cannot go back, else rewind — files and other sessions play no part', () => {
  assert.equal(rewindStep({ conversation: true }), 'rewind')
  assert.equal(rewindStep({ conversation: false }), 'refuse')
  const busy_runs = [{ id: 'b', title: 'B', project_id: 'p1' }]
  assert.equal(rewindStep({ conversation: true, files: { changes: [{ path: 'a' }], kept: ['b'] }, busy_runs }), 'rewind')
})

test('canRewind: a stopped Claude / Codex session, whatever its snapshots; not while running or sending, nor for another engine', () => {
  for (const engine of ['claude', 'codex']) {
    for (const status of ['done', 'stopped', 'failed']) assert.equal(canRewind(run({ engine, status }), idle), true, `${engine} ${status}`)
  }
  assert.equal(canRewind(run({ status: 'running' }), idle), false)
  assert.equal(canRewind(run({ status: 'fetched' }), idle), false)
  assert.equal(canRewind(run({ engine: 'shell' }), idle), false)
  assert.equal(canRewind(null, idle), false)
  assert.equal(canRewind(run(), { running: true, sending: false }), false)
  assert.equal(canRewind(run(), { running: false, sending: true }), false)
  // A Conductor worker can be rewound; only Edit and resend leaves it to its conductor.
  assert.equal(canRewind(run({ role: 'worker', conductor_run_id: 'c1' }), idle), true)
  assert.equal(canEditResend(run({ role: 'worker', conductor_run_id: 'c1' }), idle), false)
})

test('canRewind / canEditResend: never on a session synced from the CLI (it is forked instead)', () => {
  assert.equal(canRewind(run({ mirrored: true }), idle), false)
  assert.equal(canEditResend(run({ mirrored: true }), idle), false)
  assert.equal(canRewind(run({ mirrored: false }), idle), true)
})

const t = (key, params) => (params ? `${key}${JSON.stringify(params)}` : key)

test('editResendRefusal: only a conversation that cannot go back refuses', () => {
  assert.equal(
    editResendRefusal({ conversation: false, conversation_reason: 'session_changed' }, t),
    'run.editResend.cannotRewind{"reason":"run.rewind.reason.session_changed"}',
  )
  const busy_runs = [{ id: 'b', title: 'B', project_id: 'p1' }]
  assert.equal(editResendRefusal({ conversation: true, conversation_reason: null, busy_runs, files: { changes: [{ path: 'a' }] } }, t), null)
})

test('rewindErrorKey / rewindErrorMessage: run_active, log_changed and cannot_rewind have messages; the old snapshot and folder refusals are gone', () => {
  assert.deepEqual([...REWIND_ERRORS], ['run_active', 'log_changed', 'cannot_rewind'])
  for (const code of REWIND_ERRORS) assert.equal(rewindErrorKey(code), `run.rewind.errors.${code}`)
  assert.equal(rewindErrorKey('cannot_rewind: engine'), 'run.rewind.errors.cannot_rewind')
  for (const old of ['folder_busy: []', 'files_changed', 'snapshot_damaged: blob abc']) assert.equal(rewindErrorKey(old), null, old)
  assert.equal(rewindErrorKey(new Error('boom')), null)
  assert.equal(rewindErrorMessage('log_changed', t), 'run.rewind.errors.log_changed')
  assert.equal(rewindErrorMessage('boom', t), 'boom')
})
