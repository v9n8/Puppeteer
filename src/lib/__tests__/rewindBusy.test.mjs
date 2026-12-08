// Unit tests for lib/rewindBusy.ts (the sessions that block a rewind, named).
// Run: node --test src/lib/__tests__/rewindBusy.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  BUSY_NAMES_SHOWN, busyNamesText, busyRunLabel, busyRunsMessage, busyRunsOfError, busyRunsShown, editResendRefusal,
  rewindErrorMessage,
} from '../rewindBusy.ts'

// Echoes the key and its params, so a test sees which message and with what.
const t = (key, p) => (p ? `${key}${JSON.stringify(p)}` : key)
const run = (id, title = null, project_id = 'p1') => ({ id, title, project_id })
const refusal = (list) => `folder_busy: ${JSON.stringify(list)}`

test('busyRunsOfError: the sessions of a folder_busy refusal, a title holding ":" included', () => {
  const list = [run('bb297d52-aaaa', 'Fix: the dialog'), run('c', null, null)]
  assert.deepEqual(busyRunsOfError(refusal(list)), list)
})

test('busyRunsOfError: folder_busy without a readable list gives an empty list', () => {
  assert.deepEqual(busyRunsOfError('folder_busy'), [])
  assert.deepEqual(busyRunsOfError('folder_busy: '), [])
  assert.deepEqual(busyRunsOfError('folder_busy: [{"id":'), [])
  assert.deepEqual(busyRunsOfError('folder_busy: {"id":"b"}'), [])
})

test('busyRunsOfError: entries without an id are dropped, odd fields read as null', () => {
  const e = refusal([{ title: 'no id' }, { id: '' }, 7, null, { id: 'b', title: 3, project_id: ['p1'] }])
  assert.deepEqual(busyRunsOfError(e), [run('b', null, null)])
})

test('busyRunsOfError: any other error is not a folder_busy refusal', () => {
  assert.equal(busyRunsOfError('files_changed'), null)
  assert.equal(busyRunsOfError('snapshot_damaged: folder_busy'), null)
  assert.equal(busyRunsOfError(new Error('boom')), null)
  assert.equal(busyRunsOfError(undefined), null)
})

test('busyRunLabel: the title trimmed, else "Session" and the first 8 characters of the id', () => {
  assert.equal(busyRunLabel(run('b', '  Feedback layout '), t), 'Feedback layout')
  for (const title of [null, '', '   ']) {
    assert.equal(busyRunLabel(run('bb297d52-1234', title), t), 'run.rewind.busySession{"id":"bb297d52"}')
  }
})

test('busyRunsShown / busyNamesText: up to 3 names joined by ", ", the rest counted', () => {
  assert.equal(BUSY_NAMES_SHOWN, 3)
  const runs = ['A', 'B', 'C', 'D'].map((n) => run(n.toLowerCase(), n))
  assert.deepEqual(busyRunsShown([]), { shown: [], more: 0 })
  assert.equal(busyNamesText([], t), '')
  assert.equal(busyNamesText(runs.slice(0, 1), t), 'A')
  assert.equal(busyNamesText(runs.slice(0, 2), t), 'A, B')
  assert.equal(busyNamesText(runs.slice(0, 3), t), 'A, B, C')
  assert.deepEqual(busyRunsShown(runs), { shown: runs.slice(0, 3), more: 1 })
  assert.equal(busyNamesText(runs, t), 'A, B, C run.rewind.busyMore{"n":1}')
})

test('busyRunsMessage: the sentence with the names, or the one without when none is known', () => {
  assert.equal(busyRunsMessage([run('b', 'B')], t), 'run.rewind.errors.folder_busy{"sessions":"B"}')
  assert.equal(busyRunsMessage([], t), 'run.rewind.busyUnnamed')
})

test('rewindErrorMessage: folder_busy named or not, other refusals by key, anything else as is', () => {
  assert.equal(rewindErrorMessage(refusal([run('b', 'B')]), t), 'run.rewind.errors.folder_busy{"sessions":"B"}')
  assert.equal(rewindErrorMessage('folder_busy', t), 'run.rewind.busyUnnamed')
  assert.equal(rewindErrorMessage('folder_busy: not json', t), 'run.rewind.busyUnnamed')
  assert.equal(rewindErrorMessage('snapshot_damaged: a.txt', t), 'run.rewind.errors.snapshot_damaged')
  assert.equal(rewindErrorMessage('boom', t), 'boom')
})

test('editResendRefusal: a conversation that cannot go back wins, then a busy folder, else no refusal', () => {
  const files = (changes = []) => ({ changes, kept: [], fingerprint: 'f' })
  const busy_runs = [run('b', 'B')]
  const preview = (over) => ({ conversation: true, conversation_reason: null, files: files(), busy_runs: [], ...over })
  assert.equal(
    editResendRefusal(preview({ conversation: false, conversation_reason: 'session_changed', busy_runs }), t),
    'run.editResend.cannotRewind{"reason":"run.rewind.reason.session_changed"}',
  )
  assert.equal(
    editResendRefusal(preview({ conversation: false }), t),
    'run.editResend.cannotRewind{"reason":"run.rewind.reason.engine"}',
  )
  for (const f of [files(), files([{ path: 'a' }])]) {
    assert.equal(editResendRefusal(preview({ files: f, busy_runs }), t), 'run.rewind.errors.folder_busy{"sessions":"B"}')
  }
  assert.equal(editResendRefusal(preview({}), t), null)
  assert.equal(editResendRefusal(preview({ files: files([{ path: 'a' }]) }), t), null)
})
