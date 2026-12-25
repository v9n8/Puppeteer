// Unit tests for lib/modelDefaultsUsage.ts (Settings › Model badges, V3-63).
// Run: node --test src/lib/__tests__/modelDefaultsUsage.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { modelDefaultsUsage, defaultChangePlace, defaultChangeEngine, blankTargetKey, routingMoveLines } from '../modelDefaultsUsage.ts'

test('each default names its model under its engine', () => {
  const usage = modelDefaultsUsage(
    {
      claude_model: 'claude-opus-5-5',
      codex_model: 'gpt-5.5',
      claude_fallback_model: 'sonnet, claude-haiku-4-5',
      codex_fallback_model: 'gpt-5.1-codex-mini',
      translate_model: 'claude-haiku-4-5',
    },
    [
      { id: 'p1', name: 'A', session_defaults: { model_claude: 'claude-haiku-4-5', model_codex: null } },
      { id: 'p2', name: 'B', session_defaults: null },
    ],
  )
  assert.deepEqual(usage.claude['claude-opus-5-5'], [{ place: 'sessionDefault' }])
  assert.deepEqual(usage.codex['gpt-5.5'], [{ place: 'sessionDefault' }])
  assert.deepEqual(usage.claude['claude-haiku-4-5'], [
    { place: 'fallback' },
    { place: 'translate' },
    { place: 'project', projectId: 'p1', projectName: 'A' },
  ])
  assert.deepEqual(usage.claude.sonnet, [{ place: 'fallback' }])
  assert.deepEqual(usage.codex['gpt-5.1-codex-mini'], [{ place: 'fallback' }])
})

test('blank values name no model; each engine has its own translate model', () => {
  const usage = modelDefaultsUsage(
    { claude_model: '', codex_model: ' ', translate_model: '', translate_codex_model: 'gpt-5.4' },
    [],
  )
  assert.deepEqual(usage.claude, {})
  assert.deepEqual(usage.codex, { 'gpt-5.4': [{ place: 'translate' }] })
  const both = modelDefaultsUsage({ translate_model: 'haiku', translate_codex_model: 'gpt-5.4' }, [])
  assert.deepEqual(both.claude, { haiku: [{ place: 'translate' }] })
  assert.deepEqual(both.codex, { 'gpt-5.4': [{ place: 'translate' }] })
  assert.deepEqual(modelDefaultsUsage(null, []), { claude: {}, codex: {} })
})

test('defaultChangePlace maps the backend place to the screen that edits it', () => {
  const c = (place) => defaultChangePlace({ place, from: 'x', to: 'y' })
  assert.deepEqual(c('claude_model'), { place: 'sessionDefault', section: 'ai' })
  assert.deepEqual(c('codex_model'), { place: 'sessionDefault', section: 'ai' })
  assert.deepEqual(c('claude_fallback_model'), { place: 'fallback', section: 'ai' })
  assert.deepEqual(c('codex_fallback_model'), { place: 'fallback', section: 'ai' })
  assert.deepEqual(c('translate_model'), { place: 'translate', section: 'translate' })
  assert.deepEqual(c('translate_codex_model'), { place: 'translate', section: 'translate' })
  assert.deepEqual(c('claude_subagent_model'), { place: 'subagent', section: 'ai' })
  assert.deepEqual(c('project.default_model_claude'), { place: 'project' })
})

test('each global change is named after its engine', () => {
  const e = (place) => defaultChangeEngine({ place, from: 'x', to: 'y' })
  assert.equal(e('claude_model'), 'claude')
  assert.equal(e('codex_model'), 'codex')
  assert.equal(e('claude_fallback_model'), 'claude')
  assert.equal(e('codex_fallback_model'), 'codex')
  // One slot per place, or a project named on its own: no engine suffix.
  for (const place of ['translate_model', 'translate_codex_model', 'claude_subagent_model', 'project.default_model_claude']) {
    assert.equal(e(place), undefined, place)
  }
})

test("blankTargetKey: '' turns a fallback off, a project follows Settings, a sub-agent runs on the session's model, the rest let the engine pick", () => {
  const k = (place) => blankTargetKey({ place, from: 'x', to: '' })
  assert.equal(k('claude_fallback_model'), 'settings.ai.fallbackOff')
  assert.equal(k('codex_fallback_model'), 'settings.ai.fallbackOff')
  assert.equal(k('project.default_model_claude'), 'settings.model.save.followSettings')
  assert.equal(k('claude_subagent_model'), 'settings.ai.sameAsSession')
  assert.equal(k('claude_model'), 'settings.ai.modelDefault')
  assert.equal(k('translate_model'), 'settings.ai.modelDefault')
})

test('the save dialog words each routing move as Settings › Routing does', () => {
  const tier = (model, effort) => ({ model, effort })
  const move = (kind, from, to, extra = {}) => ({ kind, from, to, basis: null, ...extra })
  assert.deepEqual(
    routingMoveLines([
      move('search', tier('sonnet', 'low'), tier('sonnet', 'low'), { floor: tier('sonnet', 'low') }),
      move('implement', tier('opus', 'medium'), tier('sonnet', 'medium')),
      move('docs', tier('sonnet', 'medium'), null),
      move('plan', null, null, { codex: { from: tier('gpt-b', 'medium'), to: tier('gpt-a', 'medium') } }),
      move('review', null, null, {
        codex: { from: tier('gpt-x', 'high'), to: tier('gpt-y', 'high'), floor: { from: tier('gpt-x', 'medium'), to: tier('gpt-y', 'medium') } },
      }),
    ]),
    [
      'search ≥ sonnet/low',
      'implement: opus/medium → sonnet/medium',
      'docs: sonnet/medium → —',
      'plan (codex): gpt-b/medium → gpt-a/medium',
      'review (codex): gpt-x/high → gpt-y/high, ≥ gpt-y/medium',
    ],
  )
  // Nothing moves: the dialog hides the section.
  assert.deepEqual(routingMoveLines([]), [])
  assert.deepEqual(routingMoveLines(undefined), [])
})
