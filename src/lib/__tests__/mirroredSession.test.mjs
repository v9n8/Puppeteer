// Unit tests for lib/mirroredSession.ts (a prompt on a session synced from the CLI forks first).
// Run: node --test src/lib/__tests__/mirroredSession.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { formatTime } from '../dateFormat.ts'
import {
  CONTINUED_ELSEWHERE, MIRRORED_FORK_REQUIRED, cliLastWrite, continuedDialog, continuedElsewhere, forkSendMessage,
  isMirroredRun,
} from '../mirroredSession.ts'

// A `t` that echoes its key and params, so the tests see what was asked for.
const t = (key, params) => (params ? `${key} ${JSON.stringify(params)}` : key)

test('the codes match the backend contract', () => {
  assert.equal(MIRRORED_FORK_REQUIRED, 'mirrored_fork_required')
  assert.equal(CONTINUED_ELSEWHERE, 'continued_elsewhere')
})

test('isMirroredRun: only a run flagged as synced forks before sending', () => {
  assert.equal(isMirroredRun({ mirrored: true }), true)
  assert.equal(isMirroredRun({ mirrored: false }), false)
  assert.equal(isMirroredRun({}), false)
  assert.equal(isMirroredRun(null), false)
  assert.equal(isMirroredRun(undefined), false)
})

test('cliLastWrite: the transcript time of the synced card as HH:mm, null when unknown', () => {
  const at = '2026-12-23T09:41:07+00:00'
  const label = cliLastWrite({ last_activity_at: at })
  assert.ok(label)
  assert.equal(label.text, formatTime(new Date(Date.parse(at))))
  assert.match(label.text, /^\d{2}:\d{2}$/)
  assert.equal(cliLastWrite({ last_activity_at: null }), null)
  assert.equal(cliLastWrite({}), null)
  assert.equal(cliLastWrite({ last_activity_at: 'not a time' }), null)
  assert.equal(cliLastWrite(null), null)
})

test('continuedElsewhere: the structured refusal, null for anything else', () => {
  const named = { code: 'continued_elsewhere', session_id: 's2', run_id: 'r2' }
  assert.deepEqual(continuedElsewhere(named), named)
  const unnamed = { code: 'continued_elsewhere', session_id: 's2', run_id: null }
  assert.deepEqual(continuedElsewhere(unnamed), unnamed)
  // An absent run id is read as none.
  assert.deepEqual(continuedElsewhere({ code: 'continued_elsewhere', session_id: 's2' }), unnamed)
  for (const other of [
    'continued_elsewhere', 'run_active', undefined, null, 42, new Error('continued_elsewhere'),
    { code: 'run_active', session_id: 's2', run_id: 'r2' },
    { code: 'continued_elsewhere', session_id: 7, run_id: 'r2' },
    { code: 'continued_elsewhere', session_id: 's2', run_id: 3 },
  ]) {
    assert.equal(continuedElsewhere(other), null, JSON.stringify(other))
  }
})

test('forkSendMessage: what the fork goes with, then the CLI last write when known', () => {
  const at = '2026-12-23T09:41:07+00:00'
  const time = formatTime(new Date(Date.parse(at)))
  assert.equal(
    forkSendMessage({ last_activity_at: at }, t),
    `mirroredSession.confirm.message\nmirroredSession.confirm.lastWrite {"time":"${time}"}`,
  )
  assert.equal(forkSendMessage({ last_activity_at: null }, t), 'mirroredSession.confirm.message')
})

test('continuedDialog: Open only when a run is named and this window can open it', () => {
  const named = { code: 'continued_elsewhere', session_id: 's2', run_id: 'r2' }
  assert.deepEqual(continuedDialog(named, true), { message: 'mirroredSession.continued.message', openRunId: 'r2' })
  // A session pop-out stays on its one session: Close only.
  assert.deepEqual(continuedDialog(named, false), { message: 'mirroredSession.continued.message', openRunId: null })
  const unnamed = { ...named, run_id: null }
  assert.deepEqual(continuedDialog(unnamed, true), { message: 'mirroredSession.continued.messageMissing', openRunId: null })
})

const source = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

test('Fork and send has the focus when its dialog opens, so Enter confirms', () => {
  const flow = source('components/sessions/useMirroredSend.ts')
  const dialog = flow.slice(flow.indexOf("title: t('mirroredSession.confirm.title')"))
  assert.match(dialog.slice(0, 400), /focusConfirm: true/)
})

test('a session command (Compact) on a synced session is refused before it is sent or queued', () => {
  const composer = source('components/sessions/useRunComposer.ts')
  const fn = composer.slice(composer.indexOf('function sendSlashCommand('))
  const guard = fn.indexOf('mirrored.refusesCommand()')
  assert.ok(guard > 0 && guard < fn.indexOf('sendMessage(') && guard < fn.indexOf('queueStore.enqueue('))
})
