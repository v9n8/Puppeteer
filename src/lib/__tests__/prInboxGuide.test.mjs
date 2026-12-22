// Unit tests for lib/prInboxGuide.ts: a reading guide is a new `review_pr`
// run marked `guide`, linked to its PR before it starts, started in plan mode
// with the guide prompt; never offered for an unmapped PR or twice at once.
// Run: node --test src/lib/__tests__/prInboxGuide.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  GUIDE_PERMISSION_MODE, GUIDE_PROMPT_SETTING, GUIDE_PURPOSE, canStartGuide, guideTitle, startGuideRun,
} from '../prInboxGuide.ts'

const ITEM = {
  mapped: true, project_id: 'p', repo_id: 'r', number: 44, author_login: 'alice', title: ' Fix the parser ',
  account_id: 'acc',
}

/** Recording fakes; `fail` names the steps that reject. */
function fakes({ prompt = 'GUIDE PROMPT', fail = [] } = {}) {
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
      fetchGuide: step('fetchGuide', { id: 'guide-run' }),
      onLinked: (...args) => { calls.push(['onLinked', ...args]) },
      start: step('start', undefined),
    },
  }
}

test('the setting key, purpose and mode match the backend', () => {
  assert.equal(GUIDE_PROMPT_SETTING, 'pr_inbox.guide_prompt')
  assert.equal(GUIDE_PURPOSE, 'guide')
  assert.equal(GUIDE_PERMISSION_MODE, 'plan')
})

test('the title reads Guide · PR #N · @author · title', () => {
  assert.equal(guideTitle(ITEM), 'Guide · PR #44 · @alice · Fix the parser')
  assert.equal(guideTitle({ ...ITEM, author_login: '', title: '  ' }), 'Guide · PR #44')
})

test('only a mapped PR that is not already starting a guide', () => {
  assert.equal(canStartGuide(ITEM, false), true)
  assert.equal(canStartGuide(ITEM, true), false)
  assert.equal(canStartGuide({ ...ITEM, mapped: false }, false), false)
  assert.equal(canStartGuide({ ...ITEM, project_id: null }, false), false)
  assert.equal(canStartGuide({ ...ITEM, repo_id: null }, false), false)
})

test('a PR that already has a review or a guide can still get a new guide', () => {
  assert.equal(canStartGuide({ ...ITEM, existing_run_id: 'rev', guide_run_id: 'old' }, false), true)
})

test('prompt, then a guide run, linked before it starts in plan mode with the prompt', async () => {
  const { calls, deps } = fakes()
  assert.equal(await startGuideRun(ITEM, deps), 'guide-run')
  assert.deepEqual(calls, [
    ['loadPrompt'],
    ['fetchGuide', { projectId: 'p', repoId: 'r', number: 44, title: 'Guide · PR #44 · @alice · Fix the parser', accountId: 'acc', purpose: 'guide' }],
    ['onLinked', 'guide-run'],
    ['start', 'guide-run', 'GUIDE PROMPT', 'plan'],
  ])
})

test('a prompt that fails to load creates no run', async () => {
  const { calls, deps } = fakes({ fail: ['loadPrompt'] })
  await assert.rejects(startGuideRun(ITEM, deps), /loadPrompt failed/)
  assert.deepEqual(calls.map(c => c[0]), ['loadPrompt'])
})

test('a failed fetch links nothing and starts nothing', async () => {
  const { calls, deps } = fakes({ fail: ['fetchGuide'] })
  await assert.rejects(startGuideRun(ITEM, deps), /fetchGuide failed/)
  assert.deepEqual(calls.map(c => c[0]), ['loadPrompt', 'fetchGuide'])
})

test('a failed start keeps the link so the guide can still be opened', async () => {
  const { calls, deps } = fakes({ fail: ['start'] })
  await assert.rejects(startGuideRun(ITEM, deps), /start failed/)
  assert.deepEqual(calls.map(c => c[0]), ['loadPrompt', 'fetchGuide', 'onLinked', 'start'])
})
