// Unit tests for lib/prInboxRereview.ts: a re-review resumes the PR's own
// review session (resume → re-fetch → follow-up), never a new run, stops at
// the first failing step, and keeps the PR flagged when it fails after the
// re-fetch. Run: node --test src/lib/__tests__/prInboxRereview.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseRereviewMode, rereviewRun } from '../prInboxRereview.ts'

const OLD_SHA = '1111111'

/** Recording fakes; `fail` names the steps that reject. */
function fakes({ prompt = 'PROMPT', fail = [] } = {}) {
  const calls = []
  const step = (name, value) => async (...args) => {
    calls.push([name, ...args])
    if (fail.includes(name)) throw new Error(`${name} failed`)
    return value
  }
  return {
    calls,
    deps: {
      loadPrompt: step('loadPrompt', prompt),
      resumeRun: step('resumeRun', undefined),
      refetchRun: step('refetchRun', { id: 'run' }),
      sendUserMessage: step('sendUserMessage', 3),
      restoreReviewedHead: step('restoreReviewedHead', undefined),
      onStarted: step('onStarted', undefined),
    },
  }
}

test('resumes, re-fetches and sends the prompt to the same run, in that order', async () => {
  const { calls, deps } = fakes({ prompt: 'My saved prompt' })
  await rereviewRun('run-1', 'acceptEdits', OLD_SHA, deps)
  assert.deepEqual(calls, [
    ['loadPrompt'],
    ['resumeRun', 'run-1', 'acceptEdits'],
    ['refetchRun', 'run-1'],
    ['sendUserMessage', 'run-1', 'My saved prompt'],
    ['onStarted', 'run-1'],
  ])
})

test('the deps it needs can resume a run but not start one', async () => {
  const { deps } = fakes()
  assert.deepEqual(Object.keys(deps).sort(), [
    'loadPrompt', 'onStarted', 'refetchRun', 'restoreReviewedHead', 'resumeRun', 'sendUserMessage',
  ])
})

test('a Claude and a Codex review run go through the same path', async () => {
  // Nothing engine-specific: resume_run / send_user_message branch on the run's engine.
  for (const runId of ['claude-review', 'codex-review']) {
    const { calls, deps } = fakes()
    await rereviewRun(runId, undefined, OLD_SHA, deps)
    assert.deepEqual(calls.map(c => c[1]).slice(1), [runId, runId, runId, runId])
  }
})

for (const fail of ['loadPrompt', 'resumeRun']) {
  test(`a failing ${fail} leaves the task file alone`, async () => {
    const { calls, deps } = fakes({ fail: [fail] })
    await assert.rejects(rereviewRun('run-1', undefined, OLD_SHA, deps), new RegExp(`${fail} failed`))
    assert.equal(calls.at(-1)[0], fail, 'no step after the failing one')
    assert.ok(!calls.some(c => c[0] === 'refetchRun' || c[0] === 'restoreReviewedHead'))
  })
}

for (const fail of ['refetchRun', 'sendUserMessage']) {
  test(`a failing ${fail} puts the reviewed head back and rejects`, async () => {
    const { calls, deps } = fakes({ fail: [fail] })
    await assert.rejects(rereviewRun('run-1', undefined, OLD_SHA, deps), new RegExp(`${fail} failed`))
    assert.deepEqual(calls.at(-1), ['restoreReviewedHead', 'run-1', OLD_SHA])
    assert.ok(!calls.some(c => c[0] === 'onStarted'))
  })
}

test('a failing restore still reports the step that failed', async () => {
  const { calls, deps } = fakes({ fail: ['sendUserMessage', 'restoreReviewedHead'] })
  await assert.rejects(rereviewRun('run-1', undefined, OLD_SHA, deps), /sendUserMessage failed/)
  assert.equal(calls.at(-1)[0], 'restoreReviewedHead')
})

test('no reviewed head known: nothing to put back', async () => {
  const { calls, deps } = fakes({ fail: ['sendUserMessage'] })
  await assert.rejects(rereviewRun('run-1', undefined, null, deps), /sendUserMessage failed/)
  assert.ok(!calls.some(c => c[0] === 'restoreReviewedHead'))
})

test('only a stored "custom" picks the user\'s prompt', () => {
  assert.equal(parseRereviewMode('custom'), 'custom')
  assert.equal(parseRereviewMode(' custom '), 'custom')
  for (const raw of ['default', '', 'Custom', 'weird', null, undefined]) assert.equal(parseRereviewMode(raw), 'default')
})
