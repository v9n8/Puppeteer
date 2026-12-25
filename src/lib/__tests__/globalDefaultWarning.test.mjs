// Saving a global engine or default model first shows the projects that follow
// it but whose own model list (Project › Model) turns it off.
import test from 'node:test'
import assert from 'node:assert/strict'
import { blockedFollowers, followerNoticePlan } from '../globalDefaultWarning.ts'
import { ALL_MODELS_ON, intersectEnabled } from '../enabledModels.ts'

const NEW_MODEL = 'claude-opus-5-5[1m]'
// Lists of each project's own models (Settings has every model on).
const lists = {
  c: { claude: ['claude-opus-5-5', 'claude-sonnet-4-6'], codex: null },
  d: { claude: ['claude-sonnet-4-6'], codex: null },
  e: { claude: [NEW_MODEL], codex: ['gpt-5.4'] },
}
const enabledFor = (id) => intersectEnabled(ALL_MODELS_ON, lists[id] ?? null)
const settings = { default_engine: 'claude', claude_model: NEW_MODEL, codex_model: 'gpt-5.5' }
const MODEL = ['claude_model']
const ENGINE = ['default_engine']

test('a project following the model whose own list turns the new model off is named', () => {
  const projects = [{ id: 'c', name: 'C', session_defaults: {} }]
  assert.deepEqual(blockedFollowers(projects, settings, enabledFor, MODEL), [{ id: 'c', name: 'C' }])
})

test('a project pinned to a model its list allows is not named', () => {
  const projects = [{ id: 'd', name: 'D', session_defaults: { model_claude: 'claude-sonnet-4-6' } }]
  assert.deepEqual(blockedFollowers(projects, settings, enabledFor, MODEL), [])
})

test('nothing blocked gives no names', () => {
  const projects = [
    { id: 'e', name: 'E', session_defaults: null },
    { id: 'free', name: 'Free', session_defaults: {} },
  ]
  assert.deepEqual(blockedFollowers(projects, settings, enabledFor, MODEL), [])
})

test('a new global engine makes a project that follows it use a Codex model its list turns off', () => {
  const projects = [{ id: 'e', name: 'E', session_defaults: {} }]
  assert.deepEqual(blockedFollowers(projects, settings, enabledFor, ENGINE), [])
  assert.deepEqual(blockedFollowers(projects, { ...settings, default_engine: 'codex' }, enabledFor, ENGINE), [{ id: 'e', name: 'E' }])
  // Its own engine pinned to Claude: the global engine change does not reach it.
  const pinned = [{ id: 'e', name: 'E', session_defaults: { engine: 'claude' } }]
  assert.deepEqual(blockedFollowers(pinned, { ...settings, default_engine: 'codex' }, enabledFor, ENGINE), [])
})

test('the check only reads: projects and their lists are left as they were', () => {
  const projects = [{ id: 'c', name: 'C', session_defaults: { effort: 'low' } }]
  const before = JSON.stringify({ projects, lists })
  blockedFollowers(projects, settings, enabledFor, MODEL)
  assert.equal(JSON.stringify({ projects, lists }), before)
})

test('a project blocked through another default is not named for this one', () => {
  // C follows the Claude model, which its list turns off; only the Codex model was saved.
  const projects = [{ id: 'c', name: 'C', session_defaults: {} }]
  assert.deepEqual(blockedFollowers(projects, settings, enabledFor, ['codex_model']), [])
  // A project that pins its Codex model is not reached by a new global engine's model either.
  const pinned = [{ id: 'e', name: 'E', session_defaults: { model_codex: 'gpt-5.4' } }]
  assert.deepEqual(blockedFollowers(pinned, { ...settings, default_engine: 'codex' }, enabledFor, ['codex_model']), [])
})

test('followerNoticePlan: one notice per blocked follower, before the save', () => {
  const projects = [
    { id: 'c', name: 'C', session_defaults: {} },
    { id: 'd', name: 'D', session_defaults: { model_claude: 'claude-sonnet-4-6' } },
  ]
  const plan = followerNoticePlan(projects, settings, enabledFor, MODEL)
  assert.equal(plan.op, 'global_default_model')
  assert.equal(plan.target_label, NEW_MODEL)
  assert.deepEqual(plan.items, [
    {
      kind: 'project',
      id: 'c',
      label: 'C',
      project_id: 'c',
      action: { type: 'notice', reason_key: 'impactModel.followerBlockedReason' },
      detail_key: 'impactModel.followerBlocked',
      params: { model: NEW_MODEL },
    },
  ])
  assert.equal(plan.blocked, false)
  // Nothing written by the dialog itself: no fingerprint to check.
  assert.equal(plan.fingerprint, '')
})

test('followerNoticePlan: pinned, unblocked or a key no project follows give no item', () => {
  const pinned = [{ id: 'd', name: 'D', session_defaults: { model_claude: 'claude-sonnet-4-6' } }]
  assert.deepEqual(followerNoticePlan(pinned, settings, enabledFor, MODEL).items, [])
  const free = [{ id: 'free', name: 'Free', session_defaults: {} }]
  assert.deepEqual(followerNoticePlan(free, settings, enabledFor, MODEL).items, [])
  const c = [{ id: 'c', name: 'C', session_defaults: {} }]
  assert.deepEqual(followerNoticePlan(c, settings, enabledFor, ['translate_model']).items, [])
})

test('followerNoticePlan: a new global engine names the Codex model the follower would start on', () => {
  const projects = [{ id: 'e', name: 'E', session_defaults: {} }]
  const codex = { ...settings, default_engine: 'codex' }
  const plan = followerNoticePlan(projects, codex, enabledFor, ENGINE)
  assert.equal(plan.target_label, 'codex')
  assert.equal(plan.items.length, 1)
  assert.deepEqual(plan.items[0].params, { model: 'gpt-5.5' })
})
