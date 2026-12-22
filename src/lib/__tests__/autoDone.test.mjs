// Unit tests for lib/autoDone.ts: the auto-Done switch reads 'true' only, a
// round's event payload keeps only well-formed rows, and Undo puts each run's
// previous flag back (No flag included), going on past a failure.
// Run: node --test src/lib/__tests__/autoDone.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { AUTO_DONE_EVENT, AUTO_DONE_SETTING, appliedMessage, parseApplied, parseAutoDone, undoAutoDone } from '../autoDone.ts'

test('names match the backend', () => {
  assert.equal(AUTO_DONE_SETTING, 'pr_inbox.auto_done')
  assert.equal(AUTO_DONE_EVENT, 'pr-inbox://auto-done')
})

test('the switch is on only for "true"', () => {
  assert.equal(parseAutoDone('true'), true)
  for (const raw of [undefined, null, '', 'false', 'TRUE', '1', ' true']) assert.equal(parseAutoDone(raw), false, String(raw))
})

test('parseApplied keeps the well-formed rows of a round', () => {
  const got = parseApplied({
    done_flag_id: 'done',
    runs: [
      { run_id: 'a', project_id: 'p1', previous_flag_id: 'in_review' },
      { run_id: 'b', project_id: 'p1', previous_flag_id: null },
      { run_id: '', project_id: 'p1', previous_flag_id: null },
      { run_id: 'c', project_id: 'p1', previous_flag_id: 7 },
      { project_id: 'p1' },
      null,
    ],
  })
  assert.deepEqual(got, {
    doneFlagId: 'done',
    runs: [
      { runId: 'a', projectId: 'p1', previousFlagId: 'in_review' },
      { runId: 'b', projectId: 'p1', previousFlagId: null },
    ],
  })
  for (const bad of [null, 'x', {}, { done_flag_id: '', runs: [] }, { done_flag_id: 'done', runs: 'x' }]) {
    assert.equal(parseApplied(bad), null, JSON.stringify(bad))
  }
})

test('undoAutoDone restores every previous flag and reports the failures', async () => {
  const calls = []
  const setFlag = async (runId, flagId) => {
    calls.push([runId, flagId])
    if (runId === 'bad') throw new Error('gone')
  }
  const runs = [
    { runId: 'a', projectId: 'p1', previousFlagId: 'in_review' },
    { runId: 'bad', projectId: 'p1', previousFlagId: 'todo' },
    { runId: 'b', projectId: 'p2', previousFlagId: null },
  ]
  const result = await undoAutoDone(runs, setFlag)
  assert.deepEqual(calls, [['a', 'in_review'], ['bad', 'todo'], ['b', null]])
  assert.deepEqual(result, { done: ['a', 'b'], failed: ['bad'] })
})

test('the toast says how many runs were set, in the plural form for that count', () => {
  const t = (key, params, plural) => `${key}:${params.n}:${plural}`
  assert.equal(appliedMessage(3, t), 'prInbox.autoDone.applied:3:3')
  assert.equal(appliedMessage(1, t), 'prInbox.autoDone.applied:1:1')
})
